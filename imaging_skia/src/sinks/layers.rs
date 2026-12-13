// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::{SkCanvasSink, SkPictureRecorderSink};
use crate::{
    Error, SceneRenderError,
    brushes::map_blend_mode,
    caches::ImageCache,
    filters::{self, GroupFilter, save_filter_layer, save_group_layer},
    geometry::{
        bez_to_sk_path, geometry_to_bez_path, geometry_to_sk_path, path_with_fill_rule, set_matrix,
    },
    text::SkiaFontCache,
};
use imaging::{
    ClipRef, ContextRef, GroupRef, MaskColorSpace, MaskMode, PaintSink,
    filter::{FilterEffects, FilterEffectsRef},
    record::{self, ContextNote, replay_transformed},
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
    context_trace: Option<ContextTrace>,
}

#[derive(Debug)]
struct ContextTrace {
    active: Vec<ContextNote>,
    failure: Vec<ContextNote>,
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
    backdrop: Option<GroupFilter>,
    filter_transform: Affine,
    composite: imaging::Composite,
    mode: MaskMode,
    transform: Affine,
    mask: record::Scene,
    pub(super) content: record::Scene,
    nested_group_depth: u32,
    entry_contexts: Option<Vec<ContextNote>>,
}

impl StreamState {
    pub(super) fn new() -> Self {
        Self {
            tolerance: 0.1,
            error: None,
            clip_depth: 0,
            group_stack: Vec::new(),
            context_trace: None,
        }
    }

    pub(super) fn start_trace(&mut self, active: Vec<ContextNote>) {
        self.context_trace = Some(ContextTrace {
            active,
            failure: Vec::new(),
        });
    }

    pub(super) fn push_context(&mut self, context: ContextRef<'_>) {
        if let Some(trace) = &mut self.context_trace {
            trace.active.push(ContextNote::from(context));
            if let Some(frame) = active_masked_group_mut(self) {
                frame.content.push_context_ref(context);
            }
        }
    }

    pub(super) fn pop_context(&mut self) {
        if let Some(trace) = &mut self.context_trace {
            trace.active.pop();
            if let Some(frame) = active_masked_group_mut(self) {
                frame.content.pop_context();
            }
        }
    }

    fn active_contexts(&self) -> Option<&[ContextNote]> {
        self.context_trace
            .as_ref()
            .map(|trace| trace.active.as_slice())
    }

    pub(super) fn take_failure_contexts(&mut self) -> Option<Vec<ContextNote>> {
        self.context_trace
            .as_mut()
            .map(|trace| std::mem::take(&mut trace.failure))
    }

    pub(super) fn set_error_once(&mut self, err: Error) {
        self.set_error_with_contexts(err, None);
    }

    fn set_error_with_contexts(&mut self, err: Error, contexts: Option<Vec<ContextNote>>) {
        if self.error.is_none() {
            if let Some(trace) = &mut self.context_trace {
                trace.failure = contexts.unwrap_or_else(|| trace.active.clone());
            }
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

fn push_group_impl(
    canvas: &sk::Canvas,
    group: GroupRef<'_>,
    filter: Option<GroupFilter>,
    backdrop: Option<&GroupFilter>,
) -> u8 {
    let mut paint = sk::Paint::default();
    paint.set_blend_mode(map_blend_mode(&group.composite.blend));
    paint.set_alpha_f(group.composite.alpha.clamp(0.0, 1.0));
    save_group_layers(canvas, &paint, filter.as_ref(), backdrop, None)
}

fn save_group_layers(
    canvas: &sk::Canvas,
    paint: &sk::Paint,
    filter: Option<&GroupFilter>,
    backdrop: Option<&GroupFilter>,
    bounds: Option<&sk::Rect>,
) -> u8 {
    save_group_layer(canvas, paint, backdrop, bounds);
    if let Some(filter) = filter {
        save_filter_layer(canvas, filter);
        2
    } else if backdrop.is_some() {
        // Foreground blending operates on a transparent layer before the result is
        // composited over the backdrop.
        canvas.save_layer(&sk::canvas::SaveLayerRec::default());
        2
    } else {
        1
    }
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
    entry_contexts: Option<&[ContextNote]>,
) -> bool {
    let mut sink = match font_cache {
        Some(font_cache) => {
            SkCanvasSink::new_with_caches(canvas, image_cache.cloned(), font_cache.clone())
        }
        None => SkCanvasSink::new(canvas),
    };
    sink.set_tolerance(state.tolerance);
    if let Some(contexts) = entry_contexts {
        sink.state.start_trace(contexts.to_vec());
    }
    replay_transformed(scene, &mut sink, transform);
    if let Err(err) = sink.finish() {
        state.set_error_with_contexts(err, sink.take_failure_contexts());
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
    entry_contexts: Option<&[ContextNote]>,
) -> Result<Option<GroupFilter>, SceneRenderError> {
    let mut failure_contexts = None;
    filters::build_group_filter(effects, transform, &mut |scene, bounds| {
        let mut recorder = SkPictureRecorderSink::new_with_options(
            bounds,
            false,
            image_cache.cloned(),
            font_cache.cloned(),
        );
        recorder.set_tolerance(tolerance);
        if let Some(contexts) = entry_contexts {
            recorder.state.start_trace(contexts.to_vec());
        }
        record::replay(scene, &mut recorder);
        let result = recorder.finish_recording();
        if result.is_err() {
            failure_contexts = recorder.state.take_failure_contexts();
        }
        result
    })
    .map_err(|error| SceneRenderError {
        error,
        contexts: failure_contexts.unwrap_or_else(|| entry_contexts.unwrap_or_default().to_vec()),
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
        masked.entry_contexts.as_deref(),
    ) {
        Ok(filter) => filter,
        Err(failure) => {
            state.set_error_with_contexts(failure.error, Some(failure.contexts));
            return;
        }
    };

    set_matrix(canvas, Affine::IDENTITY);
    let bounds = canvas.local_clip_bounds();
    let restores = save_group_layers(
        canvas,
        &paint,
        filter.as_ref(),
        masked.backdrop.as_ref(),
        bounds.as_ref(),
    );

    if !replay_scene_into_canvas(
        canvas,
        state,
        image_cache,
        font_cache,
        &masked.content,
        Affine::IDENTITY,
        masked.entry_contexts.as_deref(),
    ) {
        if restores > 1 {
            canvas.restore();
        }
        canvas.restore();
        return;
    }
    if restores > 1 {
        canvas.restore();
    }

    set_matrix(canvas, Affine::IDENTITY);
    let mut mask_paint = sk::Paint::default();
    mask_paint.set_anti_alias(true);
    mask_paint.set_blend_mode(sk::BlendMode::DstIn);
    if let MaskMode::Luminance { color_space } = masked.mode {
        let working_space = match color_space {
            MaskColorSpace::Srgb => sk::ColorSpace::new_srgb(),
            MaskColorSpace::LinearSrgb => sk::ColorSpace::new_srgb_linear(),
        };
        mask_paint
            .set_color_filter(sk::ColorFilter::luma().with_working_color_space(working_space));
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
        masked.entry_contexts.as_deref(),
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
    let backdrop = match build_group_filter(
        group.backdrop_filters,
        group.filter_transform,
        state.tolerance,
        image_cache,
        font_cache,
        state.active_contexts(),
    ) {
        Ok(backdrop) => backdrop,
        Err(failure) => {
            let error = match failure.error {
                Error::UnsupportedFilter => Error::UnsupportedBackdropFilter,
                other => other,
            };
            state.set_error_with_contexts(error, Some(failure.contexts));
            return;
        }
    };
    if let Some(mask) = group.mask {
        // Deferred content starts with the original scopes and replays any changes to them.
        let entry_contexts = state.active_contexts().map(<[_]>::to_vec);
        state
            .group_stack
            .push(GroupFrame::Masked(Box::new(MaskedGroupFrame {
                clip: group.clip.map(ClipRef::to_owned),
                filters: group.filters.to_owned(),
                backdrop,
                filter_transform: group.filter_transform,
                composite: group.composite,
                mode: mask.mask.mode,
                transform: mask.transform,
                mask: mask.mask.scene.clone(),
                content: record::Scene::new(),
                nested_group_depth: 0,
                entry_contexts,
            })));
        return;
    }
    let filter = match build_group_filter(
        group.filters,
        group.filter_transform,
        state.tolerance,
        image_cache,
        font_cache,
        state.active_contexts(),
    ) {
        Ok(filter) => filter,
        Err(failure) => {
            state.set_error_with_contexts(failure.error, Some(failure.contexts));
            return;
        }
    };
    let clip = group.clip.as_ref().map(|clip| clip.clone().to_owned());
    let restores = push_group_impl(canvas, group, filter, backdrop.as_ref());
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
