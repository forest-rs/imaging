// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![doc = include_str!("../README.md")]

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

pub use anyrender;
use anyrender::{BoxShadowGeometry, BoxShadowKind, Paint, PaintRef, PaintScene};
use imaging::filter::FilterEffects;
use imaging::kurbo::{Affine, Shape, Stroke, Vec2};
use imaging::peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use imaging::record::{AppliedMask, Clip, Draw, Geometry, Glyph, GlyphRun, Group, Mask, Scene};
use imaging::validation::ValidationError;
use imaging::{
    AntiAliasing, Brush, Composite, Filter, GlyphPixelSnap, GlyphStyle, ImageBrushRef,
    MaskColorSpace, MaskMode, Pattern,
};

#[cfg(test)]
mod tests;

mod filters;

const MAX_DEPTH: usize = 32;

/// Convert an existing `AnyRender` recording into a validated Imaging scene.
pub fn from_scene(scene: &anyrender::Scene) -> Result<Scene, Error> {
    let mut builder = SceneBuilder::new();
    scene.replay(&mut builder, Affine::IDENTITY);
    builder.finish()
}

/// A failure to translate the painting commands or validate their result.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// There was no layer to pop.
    UnexpectedPop,
    /// The producer left at least one layer open.
    UnclosedLayers,
    /// A renderer-specific resource has no image data to record.
    ResourcePaint(anyrender::ResourceId),
    /// A custom paint has no portable representation.
    CustomPaint,
    /// Imaging uses nonzero winding for filled glyphs.
    EvenOddGlyphFill,
    /// A foreground filter cannot be represented.
    UnsupportedFilter {
        /// Zero-based index of the unsupported graph node.
        index: usize,
    },
    /// Imaging backdrop filters cannot preserve arbitrary graph regions.
    BackdropFilter,
    /// Nested drawings exceeded the adapter's recursion limit.
    NestingLimit,
    /// The translated drawing failed Imaging validation.
    InvalidScene(ValidationError),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnexpectedPop => "pop_layer called without a matching layer",
            Self::UnclosedLayers => "painting ended with open layers",
            Self::ResourcePaint(id) => {
                return write!(
                    f,
                    "cannot record renderer resource {} as an image",
                    id.into_ffi()
                );
            }
            Self::CustomPaint => "cannot record a custom paint",
            Self::EvenOddGlyphFill => "Imaging only supports nonzero winding for filled glyphs",
            Self::UnsupportedFilter { index } => {
                return write!(f, "unsupported foreground filter at node {index}");
            }
            Self::BackdropFilter => "cannot preserve the backdrop filter graph",
            Self::NestingLimit => "too many nested drawings",
            Self::InvalidScene(error) => return error.fmt(f),
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::InvalidScene(error) => Some(error),
            _ => None,
        }
    }
}

/// An `AnyRender` painting target that builds an owned Imaging scene.
///
/// Pass this to existing code taking `&mut impl PaintScene`. Since the trait's
/// methods return no result, the first translation error is reported by
/// [`finish`](Self::finish). [`PaintScene::reset`] discards both content and errors.
#[derive(Debug, Default)]
pub struct SceneBuilder {
    ops: Vec<Op>,
    layers: Vec<Layer>,
    patterns: HashMap<u64, Pattern>,
    depth: usize,
    error: Option<Error>,
}

// AnyRender can mask earlier siblings retroactively. Hold the owned payloads
// until we know which siblings need to be enclosed in a masked group.
#[derive(Debug)]
enum Op {
    Draw(Draw),
    PushGroup(Group),
    PushClip(Clip),
    PushMask(Mask),
    PopGroup,
    PopClip,
}

#[derive(Debug)]
struct Layer {
    start: usize,
    kind: LayerKind,
}

#[derive(Debug)]
enum LayerKind {
    Group,
    Clip,
    Mask(MaskMode, Box<Clip>),
}

fn emit(scene: &mut Scene, ops: impl IntoIterator<Item = Op>) {
    for op in ops {
        match op {
            Op::Draw(draw) => {
                scene.draw(draw);
            }
            Op::PushGroup(group) => {
                scene.push_group(group);
            }
            Op::PushClip(clip) => {
                scene.push_clip(clip);
            }
            Op::PushMask(mask) => {
                let id = scene.define_mask(mask);
                scene.push_group(Group {
                    mask: Some(AppliedMask::new(id)),
                    ..Group::default()
                });
            }
            Op::PopGroup => scene.pop_group(),
            Op::PopClip => scene.pop_clip(),
        }
    }
}

impl SceneBuilder {
    /// Start a fresh recording.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Return the validated scene, or an error instead of a partial recording.
    pub fn finish(self) -> Result<Scene, Error> {
        if let Some(error) = self.error {
            return Err(error);
        }
        if !self.layers.is_empty() {
            return Err(Error::UnclosedLayers);
        }
        let mut scene = Scene::new();
        emit(&mut scene, self.ops);
        scene.validate().map_err(Error::InvalidScene)?;
        Ok(scene)
    }

    fn nested(&mut self, scene: &anyrender::Scene) -> Result<Scene, Error> {
        if self.depth >= MAX_DEPTH {
            return Err(Error::NestingLimit);
        }
        let mut child = Self {
            patterns: std::mem::take(&mut self.patterns),
            depth: self.depth + 1,
            ..Self::new()
        };
        scene.replay(&mut child, Affine::IDENTITY);
        self.patterns = std::mem::take(&mut child.patterns);
        child.finish()
    }

    fn brush(&mut self, paint: PaintRef<'_>) -> Result<Brush, Error> {
        Ok(match paint {
            Paint::Solid(color) => Brush::Solid(color),
            Paint::Gradient(gradient) => Brush::Gradient(gradient.clone()),
            Paint::Image(image) => Brush::Image(ImageBrushRef::from(image).to_owned()),
            Paint::Pattern(pattern) => {
                if let Some(existing) = self.patterns.get(&pattern.id()) {
                    return Ok(Brush::Pattern(existing.clone()));
                }
                let tile = Pattern::new(self.nested(pattern.scene())?, pattern.tile());
                self.patterns.insert(pattern.id(), tile.clone());
                Brush::Pattern(tile)
            }
            Paint::Resource(resource) => return Err(Error::ResourcePaint(resource.image)),
            Paint::Custom(_) => return Err(Error::CustomPaint),
        })
    }

    fn draw(&mut self, paint: PaintRef<'_>, make: impl FnOnce(Brush) -> Draw) {
        if self.error.is_none() {
            match self.brush(paint) {
                Ok(brush) => self.ops.push(Op::Draw(make(brush))),
                Err(error) => self.error = Some(error),
            }
        }
    }

    fn open(&mut self, kind: LayerKind) {
        self.layers.push(Layer {
            start: self.ops.len(),
            kind,
        });
    }
}

fn geometry(shape: &impl Shape) -> Geometry {
    if let Some(rect) = shape.as_rect() {
        Geometry::Rect(rect)
    } else if let Some(rect) = shape.as_rounded_rect() {
        Geometry::RoundedRect(rect)
    } else {
        Geometry::Path(shape.to_path(0.1))
    }
}

fn clip_shape(fill_rule: Fill, transform: Affine, shape: &impl Shape) -> Clip {
    Clip::Fill {
        fill_rule,
        transform,
        shape: geometry(shape),
    }
}

fn coverage(aa: anyrender::AntiAliasing) -> AntiAliasing {
    match aa {
        anyrender::AntiAliasing::Enabled => AntiAliasing::Enabled,
        anyrender::AntiAliasing::Disabled => AntiAliasing::Disabled,
    }
}

impl anyrender::RenderContext for SceneBuilder {}

impl PaintScene for SceneBuilder {
    fn reset(&mut self) {
        *self = Self::new();
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<anyrender::Filter>>,
        backdrop_filter: Option<Arc<anyrender::Filter>>,
    ) {
        if self.error.is_some() {
            return;
        }
        if backdrop_filter.is_some() {
            self.error = Some(Error::BackdropFilter);
            return;
        }
        let filters = match filter
            .as_deref()
            .map(|graph| self.filters(graph))
            .transpose()
        {
            Ok(filters) => filters.unwrap_or_default(),
            Err(error) => {
                self.error = Some(error);
                return;
            }
        };
        self.ops.push(Op::PushGroup(Group {
            filters,
            clip: Some(clip_shape(fill, transform, clip)),
            filter_transform: transform,
            composite: Composite::new(blend.into(), alpha),
            ..Group::default()
        }));
        self.open(LayerKind::Group);
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        if self.error.is_none() {
            self.ops
                .push(Op::PushClip(clip_shape(fill, transform, clip)));
            self.open(LayerKind::Clip);
        }
    }

    fn push_mask_layer(
        &mut self,
        fill: Fill,
        mode: anyrender::MaskMode,
        transform: Affine,
        clip: &impl Shape,
    ) {
        if self.error.is_none() {
            if self.depth >= MAX_DEPTH {
                self.error = Some(Error::NestingLimit);
                return;
            }
            self.depth += 1;
            let mode = match mode {
                anyrender::MaskMode::Alpha => MaskMode::Alpha,
                anyrender::MaskMode::Luminance => MaskMode::Luminance {
                    color_space: MaskColorSpace::Srgb,
                },
            };
            self.open(LayerKind::Mask(
                mode,
                Box::new(clip_shape(fill, transform, clip)),
            ));
        }
    }

    fn pop_layer(&mut self) {
        if self.error.is_some() {
            return;
        }
        let Some(layer) = self.layers.pop() else {
            self.error = Some(Error::UnexpectedPop);
            return;
        };
        match layer.kind {
            LayerKind::Group => self.ops.push(Op::PopGroup),
            LayerKind::Clip => self.ops.push(Op::PopClip),
            LayerKind::Mask(mode, clip) => {
                self.depth -= 1;
                let mut mask = Scene::new();
                mask.push_clip(*clip);
                emit(&mut mask, self.ops.drain(layer.start..));
                mask.pop_clip();
                let first = self.layers.last().map_or(0, |parent| parent.start);
                self.ops.insert(first, Op::PushMask(Mask::new(mode, mask)));
                self.ops.push(Op::PopGroup);
            }
        }
    }

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: anyrender::AntiAliasing,
    ) {
        self.draw(brush.into(), |brush| Draw::Stroke {
            stroke: style.clone(),
            transform,
            brush,
            brush_transform,
            shape: geometry(shape),
            anti_aliasing: coverage(anti_aliasing),
            composite: Composite::default(),
        });
    }

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: anyrender::AntiAliasing,
    ) {
        self.draw(brush.into(), |brush| Draw::Fill {
            fill_rule: style,
            transform,
            brush,
            brush_transform,
            shape: geometry(shape),
            anti_aliasing: coverage(anti_aliasing),
            composite: Composite::default(),
        });
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        pixel_snap: anyrender::GlyphPixelSnap,
        normalized_coords: &'a [i16],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = anyrender::Glyph> + Clone,
        anti_aliasing: anyrender::AntiAliasing,
    ) {
        let style = match style.into() {
            StyleRef::Fill(Fill::NonZero) => GlyphStyle::Fill,
            StyleRef::Fill(Fill::EvenOdd) => {
                self.error.get_or_insert(Error::EvenOddGlyphFill);
                return;
            }
            StyleRef::Stroke(stroke) => GlyphStyle::Stroke(stroke.clone()),
        };
        self.draw(brush.into(), |brush| {
            Draw::GlyphRun(GlyphRun {
                font_size,
                transform,
                glyph_transform,
                pixel_snap: match pixel_snap {
                    anyrender::GlyphPixelSnap::Hinted => GlyphPixelSnap::Hinted,
                    anyrender::GlyphPixelSnap::Baseline => GlyphPixelSnap::Baseline,
                    anyrender::GlyphPixelSnap::None => GlyphPixelSnap::None,
                },
                normalized_coords: normalized_coords.to_vec(),
                font_embolden: embolden,
                style,
                brush,
                composite: Composite::new(BlendMode::default(), brush_alpha),
                anti_aliasing: coverage(anti_aliasing),
                glyphs: glyphs
                    .map(|g| Glyph {
                        id: g.id,
                        x: g.x,
                        y: g.y,
                    })
                    .collect(),
                ..GlyphRun::new(font.clone())
            })
        });
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &anyrender::NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        if self.error.is_some() {
            return;
        }
        let shadow = BoxShadowGeometry::new(box_shape, offset, spread, std_dev, kind);
        if std_dev == 0.0 {
            shadow.draw_unblurred(self, transform, color);
            return;
        }
        let path = if shadow.is_inset() {
            // Include opaque samples beyond the box so blur doesn't fade its inside edges.
            let pad = 3.0 * std_dev;
            let mut path = box_shape
                .rect
                .union(shadow.shadow.rect)
                .inflate(pad, pad)
                .to_path(0.1);
            path.extend(shadow.shadow.to_path(0.1).reverse_subpaths());
            path
        } else {
            shadow.unblurred_path()
        };
        self.ops.push(Op::PushGroup(Group {
            clip: shadow.needs_clip().then(|| Clip::Fill {
                fill_rule: Fill::NonZero,
                transform,
                shape: Geometry::Path(shadow.area),
            }),
            filters: FilterEffects::Chain(vec![Filter::blur(std_dev)]),
            filter_transform: transform,
            ..Group::default()
        }));
        self.fill(
            Fill::NonZero,
            transform,
            color,
            None,
            &path,
            anyrender::AntiAliasing::Enabled,
        );
        self.ops.push(Op::PopGroup);
    }
}
