// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Advisory diagnostics for `imaging` command streams and retained scenes.
//!
//! Unlike [`crate::record::Scene::validate`], diagnostics report suspicious or wasteful patterns
//! that are still structurally valid.
//!
//! Use [`DiagnosingSink`] when you want stream-local findings while painting into another sink.
//! [`crate::record::Scene::diagnose`] is the retained convenience entry point; it replays the
//! scene into a `DiagnosingSink` and may add retained-only findings in the future.

use alloc::{sync::Arc, vec::Vec};

use peniko::BlendMode;

use crate::{BrushRef, GeometryRef};

use crate::{
    BlurredRoundedRect, ClipRef, Composite, ContextRef, FillRef, GlyphRunRef, GroupRef, PaintSink,
    SourceLocationRef, StrokeRef,
    paint::NullSink,
    record::{ContextNote, Glyph, ResolvedSourceLocation, Scene},
};

/// Scope of a diagnostic kind.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticScope {
    /// The finding can be produced while streaming commands through a [`PaintSink`].
    StreamLocal,
    /// The finding requires retained-scene inspection and only appears through
    /// [`crate::record::Scene::diagnose`].
    RetainedScene,
}

/// Severity of a diagnostic.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DiagnosticLevel {
    /// Suspicious or wasteful content that is still structurally valid.
    Warning,
}

/// Kind of diagnostic reported by [`DiagnosingSink`] or [`Scene::diagnose`].
///
/// Additional kinds may be added over time. Include a wildcard arm when matching this enum.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DiagnosticKind {
    /// A context scope contains no draws or filters that can generate pixels.
    EmptyContext,
    /// A clip scope contains no draws or filters that can generate pixels.
    EmptyClip,
    /// An isolated group contains no draws or filters that can generate pixels.
    EmptyGroup,
    /// A draw uses normal source-over blending with a fully transparent source.
    TransparentDraw,
    /// An unfiltered group uses normal source-over blending with zero opacity.
    TransparentGroup,
    /// An isolated group has no clip, no mask, no filters, and default compositing.
    /// Isolation can still affect how the contents blend with the backdrop. Removing the group
    /// can change the rendered pixels.
    IdentityGroup,
    /// A group references a retained mask with no draws or filters that can generate pixels.
    EmptyMaskScene,
    /// A path-backed clip or draw contains no path elements.
    EmptyPath,
    /// A filled rectangle or rounded rectangle has zero width or height.
    ZeroAreaRect,
    /// A stroke-backed clip or draw has zero width.
    ZeroWidthStroke,
    /// A glyph run contains no positioned glyphs.
    EmptyGlyphRun,
    /// A blurred rounded rectangle uses a zero standard deviation.
    ZeroBlurredRoundedRect,
}

impl DiagnosticKind {
    /// Return whether this finding can be produced during streaming or requires retained-scene
    /// inspection.
    #[must_use]
    pub const fn scope(self) -> DiagnosticScope {
        match self {
            Self::EmptyContext
            | Self::EmptyClip
            | Self::EmptyGroup
            | Self::TransparentDraw
            | Self::TransparentGroup
            | Self::IdentityGroup
            | Self::EmptyMaskScene
            | Self::EmptyPath
            | Self::ZeroAreaRect
            | Self::ZeroWidthStroke
            | Self::EmptyGlyphRun
            | Self::ZeroBlurredRoundedRect => DiagnosticScope::StreamLocal,
        }
    }

    /// Short human-readable description of the finding.
    #[must_use]
    pub const fn summary(self) -> &'static str {
        match self {
            Self::EmptyContext => "context contains no draws or pixel-generating filters",
            Self::EmptyClip => "clip contains no draws or pixel-generating filters",
            Self::EmptyGroup => "group contains no draws or pixel-generating filters",
            Self::TransparentDraw => "source-over draw is fully transparent",
            Self::TransparentGroup => "unfiltered source-over group has zero opacity",
            Self::IdentityGroup => {
                "isolated group uses default compositing without clip, mask, or filters"
            }
            Self::EmptyMaskScene => "group mask contains no draws or pixel-generating filters",
            Self::EmptyPath => "path contains no elements",
            Self::ZeroAreaRect => "filled rectangle has zero width or height",
            Self::ZeroWidthStroke => "stroke has zero width",
            Self::EmptyGlyphRun => "glyph run contains no glyphs",
            Self::ZeroBlurredRoundedRect => "blurred rounded rectangle uses zero blur",
        }
    }
}

/// A non-fatal finding reported by [`DiagnosingSink`] or [`Scene::diagnose`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    /// Severity of the finding.
    pub level: DiagnosticLevel,
    /// Machine-readable kind.
    pub kind: DiagnosticKind,
    /// Command index associated with the finding.
    pub command_index: u32,
    /// Context stack active at the associated command, outermost first.
    pub contexts: Vec<ContextNote>,
}

impl Diagnostic {
    fn at(kind: DiagnosticKind, command_index: u32, contexts: &[ContextFrame]) -> Self {
        Self {
            level: DiagnosticLevel::Warning,
            kind,
            command_index,
            contexts: contexts.iter().map(|frame| frame.note.clone()).collect(),
        }
    }

    /// Short human-readable description of the finding.
    #[must_use]
    pub const fn summary(&self) -> &'static str {
        self.kind.summary()
    }
}

#[derive(Clone, Debug)]
struct ContextFrame {
    note: ContextNote,
    command_index: u32,
    draw_count: u32,
}

#[derive(Debug)]
struct ScopeFrame {
    command_index: u32,
    draw_count: u32,
    contexts: Arc<Vec<ContextFrame>>,
}

impl ScopeFrame {
    fn diagnostic(&self, kind: DiagnosticKind) -> Diagnostic {
        Diagnostic::at(kind, self.command_index, &self.contexts)
    }
}

#[derive(Debug)]
struct GroupFrame {
    scope: ScopeFrame,
    is_identity: bool,
}

/// A [`PaintSink`] wrapper that collects advisory diagnostics while forwarding commands.
///
/// This is the stream-local counterpart to [`Scene::diagnose`]. It observes the same borrowed
/// command stream a backend sink would receive and records non-fatal findings such as empty scopes,
/// transparent draws, and other no-op or suspicious constructs.
///
/// An empty glyph run can be detected from the iterator's upper bound or when the wrapped sink
/// requests its first glyph. The wrapper does not advance the iterator on its own.
#[derive(Debug)]
pub struct DiagnosingSink<S> {
    inner: S,
    diagnostics: Vec<Diagnostic>,
    command_index: u32,
    draw_count: u32,
    // Open clips and groups share this stack until a context changes.
    context_stack: Arc<Vec<ContextFrame>>,
    clip_frames: Vec<ScopeFrame>,
    group_frames: Vec<GroupFrame>,
}

impl<S> DiagnosingSink<S> {
    /// Wrap a sink and collect diagnostics while forwarding commands to it.
    #[must_use]
    pub fn new(inner: S) -> Self {
        Self {
            inner,
            diagnostics: Vec::new(),
            command_index: 0,
            draw_count: 0,
            context_stack: Arc::default(),
            clip_frames: Vec::new(),
            group_frames: Vec::new(),
        }
    }

    /// Borrow the wrapped sink.
    #[must_use]
    pub fn inner(&self) -> &S {
        &self.inner
    }

    /// Mutably borrow the wrapped sink.
    #[must_use]
    pub fn inner_mut(&mut self) -> &mut S {
        &mut self.inner
    }

    /// Borrow the diagnostics accumulated so far.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Unwrap the sink, returning the wrapped sink and all collected diagnostics.
    #[must_use]
    pub fn into_inner(self) -> (S, Vec<Diagnostic>) {
        (self.inner, self.diagnostics)
    }

    fn push_diagnostic(&mut self, kind: DiagnosticKind) {
        self.diagnostics.push(Diagnostic::at(
            kind,
            self.command_index,
            &self.context_stack,
        ));
    }

    fn scope_frame(&self) -> ScopeFrame {
        ScopeFrame {
            command_index: self.command_index,
            draw_count: self.draw_count,
            contexts: Arc::clone(&self.context_stack),
        }
    }

    fn diagnose_clip(&mut self, clip: &ClipRef<'_>) {
        if let ClipRef::Fill { shape, .. } = clip
            && geometry_ref_is_zero_area_rect(shape)
        {
            self.push_diagnostic(DiagnosticKind::ZeroAreaRect);
        }
        if clip_uses_empty_path(clip) {
            self.push_diagnostic(DiagnosticKind::EmptyPath);
        }
        if clip_uses_zero_width_stroke(clip) {
            self.push_diagnostic(DiagnosticKind::ZeroWidthStroke);
        }
    }

    fn finish_command(&mut self) {
        self.command_index = self
            .command_index
            .checked_add(1)
            .expect("diagnostic command stream overflow");
    }
}

impl<S> PaintSink for DiagnosingSink<S>
where
    S: PaintSink,
{
    fn push_context(&mut self, context: ContextRef<'_>) {
        Arc::make_mut(&mut self.context_stack).push(ContextFrame {
            note: context_note(context),
            command_index: self.command_index,
            draw_count: self.draw_count,
        });
        self.inner.push_context(context);
        self.finish_command();
    }

    fn pop_context(&mut self) {
        if let Some(frame) = self.context_stack.last()
            && frame.draw_count == self.draw_count
        {
            self.diagnostics.push(Diagnostic::at(
                DiagnosticKind::EmptyContext,
                frame.command_index,
                &self.context_stack,
            ));
        }
        self.inner.pop_context();
        Arc::make_mut(&mut self.context_stack).pop();
        self.finish_command();
    }

    fn push_clip(&mut self, clip: ClipRef<'_>) {
        self.diagnose_clip(&clip);
        self.clip_frames.push(self.scope_frame());
        self.inner.push_clip(clip);
        self.finish_command();
    }

    fn pop_clip(&mut self) {
        if let Some(frame) = self.clip_frames.pop()
            && frame.draw_count == self.draw_count
        {
            self.diagnostics
                .push(frame.diagnostic(DiagnosticKind::EmptyClip));
        }
        self.inner.pop_clip();
        self.finish_command();
    }

    fn push_group(&mut self, group: GroupRef<'_>) {
        if let Some(clip) = &group.clip {
            self.diagnose_clip(clip);
        }
        if group.filters.is_empty()
            && is_normal_source_over(group.composite)
            && group.composite.alpha == 0.0
        {
            self.push_diagnostic(DiagnosticKind::TransparentGroup);
        }
        if let Some(mask) = &group.mask
            && !scene_has_paint(mask.mask.scene)
        {
            self.push_diagnostic(DiagnosticKind::EmptyMaskScene);
        }
        self.group_frames.push(GroupFrame {
            scope: self.scope_frame(),
            is_identity: group_is_identity(&group),
        });
        if filters_can_paint(group.filters) {
            self.draw_count += 1;
        }
        self.inner.push_group(group);
        self.finish_command();
    }

    fn pop_group(&mut self) {
        if let Some(frame) = self.group_frames.pop() {
            if frame.scope.draw_count == self.draw_count {
                self.diagnostics
                    .push(frame.scope.diagnostic(DiagnosticKind::EmptyGroup));
            } else if frame.is_identity {
                self.diagnostics
                    .push(frame.scope.diagnostic(DiagnosticKind::IdentityGroup));
            }
        }
        self.inner.pop_group();
        self.finish_command();
    }

    fn fill(&mut self, draw: FillRef<'_>) {
        self.draw_count += 1;
        if geometry_ref_is_zero_area_rect(&draw.shape) {
            self.push_diagnostic(DiagnosticKind::ZeroAreaRect);
        }
        if draw_uses_empty_path_fill(&draw) {
            self.push_diagnostic(DiagnosticKind::EmptyPath);
        }
        if draw_is_fully_transparent(draw.composite, draw.brush) {
            self.push_diagnostic(DiagnosticKind::TransparentDraw);
        }
        self.inner.fill(draw);
        self.finish_command();
    }

    fn stroke(&mut self, draw: StrokeRef<'_>) {
        self.draw_count += 1;
        if draw_uses_empty_path_stroke(&draw) {
            self.push_diagnostic(DiagnosticKind::EmptyPath);
        }
        if draw.stroke.width <= 0.0 {
            self.push_diagnostic(DiagnosticKind::ZeroWidthStroke);
        }
        if draw_is_fully_transparent(draw.composite, draw.brush) {
            self.push_diagnostic(DiagnosticKind::TransparentDraw);
        }
        self.inner.stroke(draw);
        self.finish_command();
    }

    fn glyph_run(&mut self, draw: GlyphRunRef<'_>, glyphs: &mut dyn Iterator<Item = Glyph>) {
        self.draw_count += 1;
        // A transparent foreground brush can still be used with a color glyph.
        if is_normal_source_over(draw.composite) && draw.composite.alpha == 0.0 {
            self.push_diagnostic(DiagnosticKind::TransparentDraw);
        }
        let mut observed = ObservedGlyphs {
            first_is_empty: None,
            glyphs,
        };
        let known_empty = observed.size_hint().1 == Some(0);
        self.inner.glyph_run(draw, &mut observed);
        if observed.first_is_empty.unwrap_or(known_empty) {
            self.push_diagnostic(DiagnosticKind::EmptyGlyphRun);
        }
        self.finish_command();
    }

    fn blurred_rounded_rect(&mut self, draw: BlurredRoundedRect) {
        self.draw_count += 1;
        if draw.std_dev == 0.0 {
            self.push_diagnostic(DiagnosticKind::ZeroBlurredRoundedRect);
        }
        if is_normal_source_over(draw.composite)
            && (draw.composite.alpha == 0.0 || draw.color.components[3] == 0.0)
        {
            self.push_diagnostic(DiagnosticKind::TransparentDraw);
        }
        self.inner.blurred_rounded_rect(draw);
        self.finish_command();
    }
}

struct ObservedGlyphs<'a> {
    glyphs: &'a mut dyn Iterator<Item = Glyph>,
    first_is_empty: Option<bool>,
}

impl Iterator for ObservedGlyphs<'_> {
    type Item = Glyph;

    fn next(&mut self) -> Option<Self::Item> {
        let next = self.glyphs.next();
        self.first_is_empty.get_or_insert(next.is_none());
        next
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.glyphs.size_hint()
    }
}

impl Scene {
    /// Analyze the retained command stream for suspicious but still structurally valid patterns.
    ///
    /// Diagnostics whose [`DiagnosticKind::scope`] is [`DiagnosticScope::StreamLocal`] are
    /// produced by replaying this scene into a [`DiagnosingSink`]. Future
    /// [`DiagnosticScope::RetainedScene`] findings may be appended here without affecting the
    /// streaming API.
    ///
    /// Call [`Scene::validate`] first when the scene may contain invalid resource references.
    ///
    /// # Panics
    ///
    /// Panics if a group references a mask ID absent from this scene.
    #[must_use]
    pub fn diagnose(&self) -> Vec<Diagnostic> {
        let mut sink = DiagnosingSink::new(NullSink);
        crate::record::replay(self, &mut sink);
        let (_, diagnostics) = sink.into_inner();
        diagnostics
    }
}

pub(crate) fn context_note(context: ContextRef<'_>) -> ContextNote {
    ContextNote {
        label: context.format(),
        source: context.source.map(resolved_source_location),
    }
}

fn resolved_source_location(source: SourceLocationRef<'_>) -> ResolvedSourceLocation {
    ResolvedSourceLocation {
        file: source.file.into(),
        line: source.line,
        column: source.column,
    }
}

fn scene_has_paint(scene: &Scene) -> bool {
    use crate::record::Command;

    scene.commands().iter().any(|command| match *command {
        Command::Draw(_) => true,
        Command::PushGroup(id) => filters_can_paint(scene.group(id).filters.as_ref()),
        _ => false,
    })
}

fn filters_can_paint(filters: crate::filter::FilterEffectsRef<'_>) -> bool {
    use crate::filter::FilterEffectsRef;

    match filters {
        FilterEffectsRef::Chain(filters) => filters
            .iter()
            .any(|filter| matches!(filter, crate::Filter::Flood { .. })),
        // A graph can generate pixels even if the group supplies no source image.
        FilterEffectsRef::Graph(_) => true,
    }
}

fn group_is_identity(group: &GroupRef<'_>) -> bool {
    group.clip.is_none()
        && group.mask.is_none()
        && group.filters.is_empty()
        && group.composite == Composite::default()
}

fn clip_uses_empty_path(clip: &ClipRef<'_>) -> bool {
    match clip {
        ClipRef::Fill { shape, .. } | ClipRef::Stroke { shape, .. } => {
            geometry_ref_is_empty_path(shape)
        }
    }
}

fn clip_uses_zero_width_stroke(clip: &ClipRef<'_>) -> bool {
    match clip {
        ClipRef::Fill { .. } => false,
        ClipRef::Stroke { stroke, .. } => stroke.width <= 0.0,
    }
}

fn draw_uses_empty_path_fill(draw: &FillRef<'_>) -> bool {
    geometry_ref_is_empty_path(&draw.shape)
}

fn draw_uses_empty_path_stroke(draw: &StrokeRef<'_>) -> bool {
    geometry_ref_is_empty_path(&draw.shape)
}

fn geometry_ref_is_empty_path(geometry: &GeometryRef<'_>) -> bool {
    match geometry {
        GeometryRef::Path(path) => path.is_empty(),
        GeometryRef::OwnedPath(path) => path.is_empty(),
        GeometryRef::Rect(_) | GeometryRef::RoundedRect(_) => false,
    }
}

fn geometry_ref_is_zero_area_rect(geometry: &GeometryRef<'_>) -> bool {
    let rect = match geometry {
        GeometryRef::Rect(rect) => *rect,
        GeometryRef::RoundedRect(rounded) => rounded.rect(),
        GeometryRef::Path(_) | GeometryRef::OwnedPath(_) => return false,
    };
    rect.is_finite()
        && rect.x0 <= rect.x1
        && rect.y0 <= rect.y1
        && (rect.x0 == rect.x1 || rect.y0 == rect.y1)
}

fn is_normal_source_over(composite: Composite) -> bool {
    composite.blend == BlendMode::default()
}

fn draw_is_fully_transparent(composite: Composite, brush: BrushRef<'_>) -> bool {
    is_normal_source_over(composite)
        && (composite.alpha == 0.0 || brush_ref_is_fully_transparent(brush))
}

fn brush_ref_is_fully_transparent(brush: BrushRef<'_>) -> bool {
    match brush {
        BrushRef::Solid(color) => color.components[3] == 0.0,
        BrushRef::Gradient(_) | BrushRef::Image(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use crate::Brush;
    use kurbo::{Affine, BezPath, Rect, Stroke};
    use peniko::{Color, Fill};

    use super::*;
    use crate::Composite;
    use crate::MaskMode;
    use crate::Painter;
    use crate::record::{
        AppliedMask, Clip, ContextId, Draw, Geometry, Group, Mask, ResolvedSourceLocation,
    };

    #[test]
    fn scope_findings_keep_the_context_at_the_opening_command() {
        let mut sink = DiagnosingSink::new(Scene::new());
        let rect = Rect::new(0.0, 0.0, 8.0, 8.0);
        let opener = ContextRef::label("opener", Some(SourceLocationRef::new("scene.rs", 3, 1)));
        let closer = ContextRef::label("closer", Some(SourceLocationRef::new("scene.rs", 8, 1)));

        sink.push_context(opener);
        sink.push_group(GroupRef::new());
        sink.push_clip(ClipRef::fill(rect));
        sink.push_group(GroupRef::new());
        sink.pop_context();
        sink.push_context(closer);
        sink.pop_group();
        sink.pop_clip();
        Painter::new(&mut sink).fill_rect(rect, Color::WHITE);
        sink.pop_group();
        sink.pop_context();

        let (scene, findings) = sink.into_inner();
        scene.validate().unwrap();
        assert_eq!(scene.diagnose(), findings);
        assert_eq!(
            findings
                .iter()
                .map(|d| (d.kind, d.command_index))
                .collect::<Vec<_>>(),
            [
                (DiagnosticKind::EmptyContext, 0),
                (DiagnosticKind::EmptyGroup, 3),
                (DiagnosticKind::EmptyClip, 2),
                (DiagnosticKind::IdentityGroup, 1),
            ]
        );
        for finding in findings {
            assert_eq!(finding.contexts, [context_note(opener)]);
        }
    }

    #[test]
    fn group_clips_report_the_same_geometry_findings_as_standalone_clips() {
        let mut sink = DiagnosingSink::new(Scene::new());
        let rect = Rect::new(0.0, 0.0, 8.0, 8.0);
        let empty = BezPath::new();
        let stroke = Stroke::new(0.0);
        for clip in [
            ClipRef::fill(Rect::new(1.0, 1.0, 1.0, 5.0)),
            ClipRef::stroke(&empty, &stroke),
        ] {
            sink.push_clip(clip.clone());
            Painter::new(&mut sink).fill_rect(rect, Color::WHITE);
            sink.pop_clip();
            sink.push_group(GroupRef::new().with_clip(clip));
            Painter::new(&mut sink).fill_rect(rect, Color::WHITE);
            sink.pop_group();
        }

        let (scene, findings) = sink.into_inner();
        scene.validate().unwrap();
        assert_eq!(scene.diagnose(), findings);
        assert_eq!(
            findings
                .iter()
                .map(|d| (d.kind, d.command_index))
                .collect::<Vec<_>>(),
            [
                (DiagnosticKind::ZeroAreaRect, 0),
                (DiagnosticKind::ZeroAreaRect, 3),
                (DiagnosticKind::EmptyPath, 6),
                (DiagnosticKind::ZeroWidthStroke, 6),
                (DiagnosticKind::EmptyPath, 9),
                (DiagnosticKind::ZeroWidthStroke, 9),
            ]
        );
    }

    #[test]
    fn diagnose_reports_zero_area_for_filled_rectangles() {
        let mut scene = Scene::new();
        let rect = Rect::new(1.0, 1.0, 1.0, 5.0);
        let line = Stroke::new(2.0);
        let mut painter = Painter::new(&mut scene);
        painter.push_clip(ClipRef::fill(rect.to_rounded_rect(1.0)));
        painter.fill_rect(rect, Color::WHITE);
        painter.pop_clip();
        painter.push_clip(ClipRef::stroke(rect, &line));
        painter.stroke(rect, &line, Color::WHITE).draw();
        painter.fill_rect(Rect::new(3.0, 3.0, 1.0, 1.0), Color::WHITE);
        painter.pop_clip();

        let diagnostics = scene.diagnose();
        assert_eq!(
            diagnostics
                .iter()
                .map(|d| (d.command_index, d.kind))
                .collect::<Vec<_>>(),
            [
                (0, DiagnosticKind::ZeroAreaRect),
                (1, DiagnosticKind::ZeroAreaRect)
            ],
        );
        assert_eq!(
            diagnostics[0].summary(),
            "filled rectangle has zero width or height"
        );
    }

    #[test]
    fn diagnose_limits_transparency_findings_to_normal_source_over() {
        use peniko::{Compose, Mix};

        let mut scene = Scene::new();
        let rect = Rect::new(0.0, 0.0, 4.0, 4.0);
        let transparent = Composite::new(BlendMode::default(), 0.0);
        let copy = Composite::new(BlendMode::new(Mix::Normal, Compose::Copy), 0.0);
        let mut painter = Painter::new(&mut scene);
        painter.with_group(GroupRef::new().with_composite(transparent), |p| {
            p.fill_rect(rect, Color::WHITE);
        });
        painter.with_group(GroupRef::new().with_composite(copy), |p| {
            p.fill_rect(rect, Color::WHITE);
        });
        let filters = [crate::Filter::flood(Color::WHITE)];
        painter.with_group(
            GroupRef::new()
                .with_filters(&filters)
                .with_composite(transparent),
            |_| {},
        );
        painter
            .fill(rect, Color::TRANSPARENT)
            .composite(copy)
            .draw();
        painter.fill(rect, Color::TRANSPARENT).draw();

        assert_eq!(
            scene
                .diagnose()
                .iter()
                .map(|d| (d.command_index, d.kind))
                .collect::<Vec<_>>(),
            [
                (0, DiagnosticKind::TransparentGroup),
                (9, DiagnosticKind::TransparentDraw)
            ],
        );
    }

    #[test]
    fn diagnosing_glyph_runs_preserves_forwarding_and_replay() {
        use alloc::sync::Arc;
        use peniko::{Blob, FontData, Style};

        let font = FontData::new(Blob::new(Arc::new([0_u8; 4])), 0);
        let style = Style::Fill(Fill::NonZero);
        let draw = || GlyphRunRef::new(&font, &style, Color::TRANSPARENT);
        let mut sink = DiagnosingSink::new(Scene::new());
        let expected_glyphs = [
            Glyph {
                id: 1,
                x: 2.0,
                y: 3.0,
            },
            Glyph {
                id: 4,
                x: 5.0,
                y: 6.0,
            },
        ];
        let mut glyphs = expected_glyphs.into_iter();
        sink.glyph_run(draw(), &mut glyphs);
        sink.glyph_run(draw(), &mut core::iter::from_fn(|| None));

        let (scene, diagnostics) = sink.into_inner();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].command_index, 1);
        assert_eq!(diagnostics[0].kind, DiagnosticKind::EmptyGlyphRun);
        assert_eq!(scene.diagnose(), diagnostics);
        let crate::record::Command::Draw(id) = scene.commands()[0] else {
            panic!("expected a draw command");
        };
        let Draw::GlyphRun(run) = scene.draw_op(id) else {
            panic!("expected a glyph run");
        };
        assert_eq!(run.glyphs, expected_glyphs);

        let mut ignoring_sink = DiagnosingSink::new(NullSink);
        ignoring_sink.glyph_run(
            draw(),
            &mut core::iter::from_fn(|| {
                panic!("the wrapped sink never asks for a glyph");
            }),
        );
        assert!(ignoring_sink.diagnostics().is_empty());
    }

    #[test]
    fn diagnose_treats_source_independent_graphs_as_paint() {
        use crate::filter::{
            FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive,
            FilterPrimitiveKind,
        };

        let region = Rect::new(0.0, 0.0, 4.0, 4.0);
        let graph = FilterGraph {
            region,
            primitives: vec![FilterPrimitive {
                subregion: Some(region),
                color_space: FilterColorSpace::Srgb,
                kind: FilterPrimitiveKind::Flood {
                    color: Color::WHITE,
                },
            }],
            output: FilterInput::Result(FilterId(0)),
        };
        let mut mask = Scene::new();
        Painter::new(&mut mask).with_group(GroupRef::new().with_filter_graph(&graph), |_| {});
        assert!(mask.diagnose().is_empty());

        let mut scene = Scene::new();
        Painter::new(&mut scene).with_group(
            GroupRef::new().with_mask(crate::MaskRef::new(MaskMode::Alpha, &mask)),
            |painter| painter.fill_rect(region, Color::WHITE),
        );
        assert!(scene.diagnose().is_empty());
    }

    #[test]
    fn diagnose_reports_empty_scopes_and_transparent_draws() {
        let mut scene = Scene::new();
        scene.push_context(
            "toolbar/button",
            Some(SourceLocationRef::new("widgets.rs", 3, 1)),
        );
        scene.push_clip(Clip::Fill {
            transform: Affine::IDENTITY,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            fill_rule: Fill::NonZero,
        });
        scene.pop_clip();
        scene.push_group(Group::default());
        scene.pop_group();
        scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(Color::TRANSPARENT),
            brush_transform: None,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            composite: Composite::default(),
        });
        scene.pop_context();

        let diagnostics = scene.diagnose();
        assert_eq!(diagnostics.len(), 3);
        assert_eq!(diagnostics[0].kind, DiagnosticKind::EmptyClip);
        assert_eq!(diagnostics[1].kind, DiagnosticKind::EmptyGroup);
        assert_eq!(diagnostics[2].kind, DiagnosticKind::TransparentDraw);
        for diagnostic in diagnostics {
            assert_eq!(diagnostic.kind.scope(), DiagnosticScope::StreamLocal);
            assert_eq!(
                diagnostic.contexts,
                vec![ContextNote {
                    label: "toolbar/button".into(),
                    source: Some(ResolvedSourceLocation {
                        file: "widgets.rs".into(),
                        line: 3,
                        column: 1,
                    }),
                }]
            );
        }
    }

    #[test]
    fn diagnose_reports_empty_context() {
        let mut scene = Scene::new();
        scene.push_context("empty", None);
        scene.pop_context();

        assert_eq!(
            scene.diagnose(),
            vec![Diagnostic {
                level: DiagnosticLevel::Warning,
                kind: DiagnosticKind::EmptyContext,
                command_index: 0,
                contexts: vec![ContextNote {
                    label: "empty".into(),
                    source: None,
                }],
            }]
        );
    }

    #[test]
    fn diagnose_is_empty_for_normal_scene() {
        let mut scene = Scene::new();
        scene.push_context("filled", None);
        scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(Color::WHITE),
            brush_transform: None,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            composite: Composite::default(),
        });
        scene.pop_context();

        assert!(scene.diagnose().is_empty());
    }

    #[test]
    fn diagnose_preserves_context_ids_from_recording() {
        let mut scene = Scene::new();
        scene.push_context("a", None);
        scene.push_context("b", None);
        scene.pop_context();
        scene.pop_context();

        assert_eq!(
            scene.context(ContextId(0)).value,
            crate::record::ContextValue::Str(crate::record::LabelId(0))
        );
        assert_eq!(
            scene.context(ContextId(1)).value,
            crate::record::ContextValue::Str(crate::record::LabelId(1))
        );
    }

    #[test]
    fn diagnose_reports_identity_groups_empty_masks_and_no_op_draw_shapes() {
        let mut scene = Scene::new();
        scene.push_context("scoped", None);

        let empty_mask = scene.define_mask(Mask::new(MaskMode::Luminance, Scene::new()));
        scene.push_group(Group {
            mask: Some(AppliedMask::new(empty_mask)),
            ..Group::default()
        });
        scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(Color::WHITE),
            brush_transform: None,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            composite: Composite::default(),
        });
        scene.pop_group();

        scene.push_group(Group::default());
        scene.draw(Draw::Fill {
            transform: Affine::IDENTITY,
            fill_rule: Fill::NonZero,
            brush: Brush::Solid(Color::WHITE),
            brush_transform: None,
            shape: Geometry::Rect(Rect::new(0.0, 0.0, 4.0, 4.0)),
            composite: Composite::default(),
        });
        scene.pop_group();

        scene.push_clip(Clip::Stroke {
            transform: Affine::IDENTITY,
            shape: Geometry::Path(BezPath::new()),
            stroke: Stroke::new(0.0),
        });
        scene.pop_clip();

        scene.draw(Draw::Stroke {
            transform: Affine::IDENTITY,
            stroke: Stroke::new(0.0),
            brush: Brush::Solid(Color::WHITE),
            brush_transform: None,
            shape: Geometry::Path(BezPath::new()),
            composite: Composite::default(),
        });
        scene.draw(Draw::BlurredRoundedRect(BlurredRoundedRect {
            transform: Affine::IDENTITY,
            rect: Rect::new(0.0, 0.0, 8.0, 8.0),
            color: Color::WHITE,
            radius: 1.0,
            std_dev: 0.0,
            composite: Composite::default(),
        }));
        scene.pop_context();

        let diagnostics = scene.diagnose();
        assert!(
            diagnostics
                .iter()
                .any(|d| d.kind == DiagnosticKind::EmptyMaskScene)
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.kind == DiagnosticKind::IdentityGroup)
        );
        assert!(
            diagnostics
                .iter()
                .filter(|d| d.kind == DiagnosticKind::EmptyPath)
                .count()
                >= 2
        );
        assert!(
            diagnostics
                .iter()
                .filter(|d| d.kind == DiagnosticKind::ZeroWidthStroke)
                .count()
                >= 2
        );
        assert!(
            diagnostics
                .iter()
                .any(|d| d.kind == DiagnosticKind::ZeroBlurredRoundedRect)
        );
        assert!(diagnostics.iter().all(|d| {
            d.contexts
                == vec![ContextNote {
                    label: "scoped".into(),
                    source: None,
                }]
        }));
    }

    #[test]
    fn diagnose_formats_structured_context_values_lazily() {
        let mut scene = Scene::new();
        scene.push_context_ref(ContextRef::widget(42, None));
        scene.push_context_ref(ContextRef::named_usize("row", 3, None));
        scene.pop_context();
        scene.pop_context();

        let diagnostics = scene.diagnose();
        assert_eq!(diagnostics.len(), 2);
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.contexts
                == vec![
                    ContextNote {
                        label: "widget=42".into(),
                        source: None,
                    },
                    ContextNote {
                        label: "row=3".into(),
                        source: None,
                    },
                ]
        }));
        assert!(diagnostics.iter().any(|diagnostic| {
            diagnostic.contexts
                == vec![ContextNote {
                    label: "widget=42".into(),
                    source: None,
                }]
        }));
    }

    #[test]
    fn diagnosing_sink_collects_stream_local_findings_while_forwarding() {
        let mut sink = DiagnosingSink::new(Scene::new());

        {
            let mut painter = Painter::new(&mut sink);
            painter.with_context("ctx", None, |p| {
                p.fill(Geometry::Path(BezPath::new()), Color::TRANSPARENT)
                    .draw();
            });
        }

        let (scene, diagnostics) = sink.into_inner();
        assert_eq!(scene.commands().len(), 3);
        assert_eq!(
            diagnostics.iter().map(|d| d.kind).collect::<Vec<_>>(),
            vec![DiagnosticKind::EmptyPath, DiagnosticKind::TransparentDraw,]
        );
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| diagnostic.kind.scope() == DiagnosticScope::StreamLocal)
        );
    }
}
