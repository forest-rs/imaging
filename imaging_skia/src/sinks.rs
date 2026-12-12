// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

mod layers;

use self::layers::{
    StreamState, active_masked_group_mut, paint_sink_pop_clip, paint_sink_pop_group,
    paint_sink_push_clip, paint_sink_push_group,
};
use imaging::record::{self, ContextNote};
use kurbo::Shape as _;
use skia_safe as sk;

use super::brushes::{brush_to_paint, map_blend_mode};
use super::caches::ImageCache;
use super::filters::draw_blurred_rounded_rect;
use super::geometry::{
    apply_stroke_style, bez_to_sk_path, f64_to_f32, path_with_fill_rule, set_matrix,
};
use super::text::{SkiaFontCache, draw_glyph_run};
use crate::Error;
use imaging::{
    BlurredRoundedRect, ClipRef, ContextRef, FillRef, GeometryRef, GlyphRunRef, GroupRef,
    PaintSink, StrokeRef,
};
use kurbo::{Affine, Rect};
use std::cell::RefCell;
use std::rc::Rc;

fn paint_sink_fill(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    draw: FillRef<'_>,
) {
    if state.error.is_some() {
        return;
    }
    if let Some(frame) = active_masked_group_mut(state) {
        frame.content.fill(draw);
        return;
    }

    set_matrix(canvas, draw.transform);
    if draw.brush.as_raster().is_none() {
        state.set_error_once(Error::UnsupportedExternalImage);
        return;
    }
    let Some(mut sk_paint) = brush_to_paint(
        draw.brush,
        draw.composite.alpha,
        draw.brush_transform.unwrap_or(Affine::IDENTITY),
        image_cache,
    ) else {
        state.set_error_once(Error::Internal("invalid image brush"));
        return;
    };
    sk_paint.set_anti_alias(draw.anti_aliasing.is_enabled());
    sk_paint.set_blend_mode(map_blend_mode(&draw.composite.blend));
    sk_paint.set_style(sk::PaintStyle::Fill);

    match draw.shape {
        GeometryRef::Rect(r) => {
            let rect = sk::Rect::new(
                f64_to_f32(r.x0),
                f64_to_f32(r.y0),
                f64_to_f32(r.x1),
                f64_to_f32(r.y1),
            );
            canvas.draw_rect(rect, &sk_paint);
        }
        GeometryRef::RoundedRect(rr) => {
            let path = rr.to_path(state.tolerance);
            let sk_path = bez_to_sk_path(&path).expect("rounded rect to sk path");
            let sk_path = path_with_fill_rule(&sk_path, draw.fill_rule);
            canvas.draw_path(&sk_path, &sk_paint);
        }
        GeometryRef::Path(p) => {
            let sk_path = bez_to_sk_path(p).expect("path to sk path");
            let sk_path = path_with_fill_rule(&sk_path, draw.fill_rule);
            canvas.draw_path(&sk_path, &sk_paint);
        }
        GeometryRef::OwnedPath(p) => {
            let sk_path = bez_to_sk_path(&p).expect("path to sk path");
            let sk_path = path_with_fill_rule(&sk_path, draw.fill_rule);
            canvas.draw_path(&sk_path, &sk_paint);
        }
    }
}

fn paint_sink_stroke(
    canvas: &sk::Canvas,
    state: &mut StreamState,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    draw: StrokeRef<'_>,
) {
    if state.error.is_some() {
        return;
    }
    if let Some(frame) = active_masked_group_mut(state) {
        frame.content.stroke(draw);
        return;
    }

    // The native stroke has a single cap for both ends.
    if draw.stroke.start_cap != draw.stroke.end_cap {
        let outline = kurbo::stroke(
            draw.shape.to_path(state.tolerance).iter(),
            draw.stroke,
            &kurbo::StrokeOpts::default(),
            state.tolerance,
        );
        let fill = FillRef::new(outline, draw.brush)
            .anti_aliasing(draw.anti_aliasing)
            .transform(draw.transform)
            .brush_transform(draw.brush_transform)
            .composite(draw.composite);
        paint_sink_fill(canvas, state, image_cache, fill);
        return;
    }
    set_matrix(canvas, draw.transform);
    if draw.brush.as_raster().is_none() {
        state.set_error_once(Error::UnsupportedExternalImage);
        return;
    }
    let Some(mut sk_paint) = brush_to_paint(
        draw.brush,
        draw.composite.alpha,
        draw.brush_transform.unwrap_or(Affine::IDENTITY),
        image_cache,
    ) else {
        state.set_error_once(Error::Internal("invalid image brush"));
        return;
    };
    sk_paint.set_anti_alias(draw.anti_aliasing.is_enabled());
    sk_paint.set_blend_mode(map_blend_mode(&draw.composite.blend));
    apply_stroke_style(&mut sk_paint, draw.stroke);

    match draw.shape {
        GeometryRef::Rect(r) => {
            let rect = sk::Rect::new(
                f64_to_f32(r.x0),
                f64_to_f32(r.y0),
                f64_to_f32(r.x1),
                f64_to_f32(r.y1),
            );
            canvas.draw_rect(rect, &sk_paint);
        }
        GeometryRef::RoundedRect(rr) => {
            let path = rr.to_path(state.tolerance);
            let sk_path = bez_to_sk_path(&path).expect("rounded rect to sk path");
            canvas.draw_path(&sk_path, &sk_paint);
        }
        GeometryRef::Path(p) => {
            let sk_path = bez_to_sk_path(p).expect("path to sk path");
            canvas.draw_path(&sk_path, &sk_paint);
        }
        GeometryRef::OwnedPath(p) => {
            let sk_path = bez_to_sk_path(&p).expect("path to sk path");
            canvas.draw_path(&sk_path, &sk_paint);
        }
    }
}

/// Borrowed adapter that streams `imaging` commands into an existing [`skia_safe::Canvas`].
pub struct SkCanvasSink<'a> {
    canvas: &'a sk::Canvas,
    image_cache: Option<Rc<RefCell<ImageCache>>>,
    font_cache: Option<SkiaFontCache>,
    state: StreamState,
}

impl core::fmt::Debug for SkCanvasSink<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SkCanvasSink")
            .field("tolerance", &self.state.tolerance)
            .field("error", &self.state.error)
            .field("clip_depth", &self.state.clip_depth)
            .field("group_depth", &self.state.group_depth())
            .finish_non_exhaustive()
    }
}

impl<'a> SkCanvasSink<'a> {
    /// Wrap an existing [`skia_safe::Canvas`].
    pub fn new(canvas: &'a sk::Canvas) -> Self {
        Self {
            canvas,
            image_cache: None,
            font_cache: None,
            state: StreamState::new(),
        }
    }

    pub(crate) fn new_with_caches(
        canvas: &'a sk::Canvas,
        image_cache: Option<Rc<RefCell<ImageCache>>>,
        font_cache: SkiaFontCache,
    ) -> Self {
        Self {
            canvas,
            image_cache,
            font_cache: Some(font_cache),
            state: StreamState::new(),
        }
    }

    /// Set the tolerance used when converting rounded rectangles to paths.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.state.tolerance = tolerance;
    }

    pub(crate) fn enable_context_trace(&mut self) {
        self.state.start_trace(Vec::new());
    }

    pub(crate) fn take_failure_contexts(&mut self) -> Option<Vec<ContextNote>> {
        self.state.take_failure_contexts()
    }

    /// Return the first deferred translation error, if any, and ensure clip/group stacks are balanced.
    pub fn finish(&mut self) -> Result<(), Error> {
        self.state.finish()
    }
}

impl PaintSink for SkCanvasSink<'_> {
    fn push_context(&mut self, context: ContextRef<'_>) {
        self.state.push_context(context);
    }

    fn pop_context(&mut self) {
        self.state.pop_context();
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        paint_sink_push_clip(self.canvas, &mut self.state, clip);
    }

    fn pop_clip(&mut self) {
        paint_sink_pop_clip(self.canvas, &mut self.state);
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        paint_sink_push_group(
            self.canvas,
            &mut self.state,
            self.image_cache.as_ref(),
            self.font_cache.as_ref(),
            group,
        );
    }

    fn pop_group(&mut self) {
        paint_sink_pop_group(
            self.canvas,
            &mut self.state,
            self.image_cache.as_ref(),
            self.font_cache.as_ref(),
        );
    }

    fn fill(&mut self, draw: FillRef<'_>) {
        paint_sink_fill(
            self.canvas,
            &mut self.state,
            self.image_cache.as_ref(),
            draw,
        );
    }

    fn stroke(&mut self, draw: StrokeRef<'_>) {
        paint_sink_stroke(
            self.canvas,
            &mut self.state,
            self.image_cache.as_ref(),
            draw,
        );
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = record::Glyph>,
    ) {
        if self.state.error.is_some() {
            return;
        }
        if let Some(frame) = active_masked_group_mut(&mut self.state) {
            frame.content.glyph_run(draw, glyphs);
            return;
        }
        if let Err(error) = draw_glyph_run(
            self.canvas,
            self.image_cache.as_ref(),
            self.font_cache.as_ref(),
            draw,
            glyphs,
        ) {
            self.state.set_error_once(error);
        }
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        if self.state.error.is_some() {
            return;
        }
        if let Some(frame) = active_masked_group_mut(&mut self.state) {
            frame.content.blurred_rounded_rect(draw);
            return;
        }
        if let Err(error) = draw_blurred_rounded_rect(self.canvas, draw) {
            self.state.set_error_once(error);
        }
    }
}

/// Owned sink that records `imaging` commands into a native [`skia_safe::Picture`].
pub struct SkPictureRecorderSink {
    recorder: sk::PictureRecorder,
    image_cache: Option<Rc<RefCell<ImageCache>>>,
    font_cache: Option<SkiaFontCache>,
    state: StreamState,
}

impl core::fmt::Debug for SkPictureRecorderSink {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SkPictureRecorderSink")
            .field("tolerance", &self.state.tolerance)
            .field("error", &self.state.error)
            .field("clip_depth", &self.state.clip_depth)
            .field("group_depth", &self.state.group_depth())
            .finish_non_exhaustive()
    }
}

impl SkPictureRecorderSink {
    /// Start recording a Skia picture with the given cull bounds.
    pub fn new(bounds: Rect) -> Self {
        Self::new_with_bbh(bounds, false)
    }

    #[cfg(feature = "gpu")]
    pub(crate) fn new_with_caches(
        bounds: Rect,
        image_cache: Option<Rc<RefCell<ImageCache>>>,
        font_cache: SkiaFontCache,
    ) -> Self {
        Self::new_with_options(bounds, false, image_cache, Some(font_cache))
    }

    /// Start recording a Skia picture with optional bounding-box hierarchy acceleration.
    pub fn new_with_bbh(bounds: Rect, use_bbh: bool) -> Self {
        Self::new_with_options(bounds, use_bbh, None, None)
    }

    fn new_with_options(
        bounds: Rect,
        use_bbh: bool,
        image_cache: Option<Rc<RefCell<ImageCache>>>,
        font_cache: Option<SkiaFontCache>,
    ) -> Self {
        let mut recorder = sk::PictureRecorder::new();
        let bounds = sk::Rect::new(
            f64_to_f32(bounds.x0),
            f64_to_f32(bounds.y0),
            f64_to_f32(bounds.x1),
            f64_to_f32(bounds.y1),
        );
        let _ = recorder.begin_recording(bounds, use_bbh);
        Self {
            recorder,
            image_cache,
            font_cache,
            state: StreamState::new(),
        }
    }

    /// Set the tolerance used when converting rounded rectangles to paths.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.state.tolerance = tolerance;
    }

    /// Finish recording and return the resulting [`skia_safe::Picture`].
    pub fn finish_picture(mut self) -> Result<sk::Picture, Error> {
        self.finish_recording()
    }

    fn finish_recording(&mut self) -> Result<sk::Picture, Error> {
        self.state.finish()?;
        self.recorder
            .finish_recording_as_picture(None)
            .ok_or(Error::Internal("finish_recording_as_picture failed"))
    }
}

impl PaintSink for SkPictureRecorderSink {
    fn push_context(&mut self, context: ContextRef<'_>) {
        self.state.push_context(context);
    }

    fn pop_context(&mut self) {
        self.state.pop_context();
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        paint_sink_push_clip(canvas, state, clip);
    }

    fn pop_clip(&mut self) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        paint_sink_pop_clip(canvas, state);
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        paint_sink_push_group(
            canvas,
            state,
            self.image_cache.as_ref(),
            self.font_cache.as_ref(),
            group,
        );
    }

    fn pop_group(&mut self) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        paint_sink_pop_group(
            canvas,
            state,
            self.image_cache.as_ref(),
            self.font_cache.as_ref(),
        );
    }

    fn fill(&mut self, draw: FillRef<'_>) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        paint_sink_fill(canvas, state, self.image_cache.as_ref(), draw);
    }

    fn stroke(&mut self, draw: StrokeRef<'_>) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        paint_sink_stroke(canvas, state, self.image_cache.as_ref(), draw);
    }

    fn glyph_run(
        &mut self,
        draw: GlyphRunRef<'_>,
        glyphs: &mut dyn Iterator<Item = record::Glyph>,
    ) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        if state.error.is_some() {
            return;
        }
        if let Some(frame) = active_masked_group_mut(state) {
            frame.content.glyph_run(draw, glyphs);
            return;
        }
        if let Err(error) = draw_glyph_run(
            canvas,
            self.image_cache.as_ref(),
            self.font_cache.as_ref(),
            draw,
            glyphs,
        ) {
            state.set_error_once(error);
        }
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        let recorder = &mut self.recorder;
        let state = &mut self.state;
        let Some(canvas) = recorder.recording_canvas() else {
            state.set_error_once(Error::Internal("picture recorder not recording"));
            return;
        };
        if state.error.is_some() {
            return;
        }
        if let Some(frame) = active_masked_group_mut(state) {
            frame.content.blurred_rounded_rect(draw);
            return;
        }
        if let Err(error) = draw_blurred_rounded_rect(canvas, draw) {
            state.set_error_once(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::Composite;
    use peniko::{Brush, Color};

    #[test]
    fn sk_canvas_sink_reports_clip_underflow() {
        let mut surface = sk::surfaces::raster_n32_premul((16, 16)).unwrap();
        let mut sink = SkCanvasSink::new(surface.canvas());
        sink.pop_clip();
        assert!(matches!(
            sink.finish(),
            Err(Error::Internal("pop_clip underflow"))
        ));
    }

    #[test]
    fn sk_picture_recorder_sink_finishes_picture() {
        let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.fill(FillRef::new(
            Rect::new(0.0, 0.0, 16.0, 16.0),
            &Brush::Solid(Color::from_rgb8(0x11, 0x22, 0x33)),
        ));
        let picture = sink.finish_picture().unwrap();
        let cull = picture.cull_rect();
        assert_eq!(cull.left, 0.0);
        assert_eq!(cull.top, 0.0);
        assert_eq!(cull.right, 32.0);
        assert_eq!(cull.bottom, 32.0);
    }

    #[test]
    fn sk_picture_recorder_sink_rejects_unbalanced_group() {
        let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 32.0, 32.0));
        sink.push_group(GroupRef::new().with_composite(Composite::default()));
        assert!(matches!(
            sink.finish_picture(),
            Err(Error::Internal("unbalanced group stack"))
        ));
    }
}
