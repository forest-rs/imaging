// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::{
    AntiAliasing, Composite, ContextRef, GeometryRef, GlyphPixelSnap, GlyphStyle, MaskMode,
};
use kurbo::{Affine, Rect, Stroke};
use peniko::{Color, Fill, Gradient, ImageAlphaType, ImageFormat, ImageSampler};

use crate::SceneArchive;
use crate::format::{
    CommandDto, DrawDto, GeometryDto, GlyphStyleDto, ResourceEntry, SerializableBrush,
    SerializableScene,
};

/// An inventory of the commands and resources stored in an archive.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveSummary {
    /// Archive format version.
    pub version: u32,
    /// Number of stored subscenes, excluding the root.
    pub subscenes: usize,
    /// Number of stored commands in the root and all subscenes.
    pub commands: usize,
    /// Number of draw commands in the root and all subscenes.
    pub draws: usize,
    /// Number of stored font resources.
    pub fonts: usize,
    /// Number of stored image resources.
    pub images: usize,
}

/// An authored context annotation and its location in the stored drawing.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchivedContext<'a> {
    /// Zero-based subscene index, or `None` for the root.
    pub subscene: Option<usize>,
    /// Zero-based command index within the containing scene.
    pub command_index: usize,
    /// Index of the enclosing context push in this scene, if any.
    pub parent_command_index: Option<usize>,
    /// The authored context, including any source location.
    pub context: ContextRef<'a>,
}

/// A stored mask use, including the group that applies it.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArchivedMask {
    /// Zero-based containing subscene index, or `None` for the root.
    pub subscene: Option<usize>,
    /// Zero-based index of the group push within the containing scene.
    pub command_index: usize,
    /// Index of the subscene that supplies the mask pixels.
    pub mask_subscene: u32,
    /// How the composited pixels determine coverage.
    pub mode: MaskMode,
    /// Transform from mask coordinates into the containing scene.
    pub transform: Affine,
}

impl SceneArchive {
    /// Count the commands and resources in the archive.
    ///
    /// This inspects the stored drawing before scene reconstruction or semantic validation.
    /// Use [`Self::to_scene`] to reconstruct and validate it.
    #[must_use]
    pub fn summary(&self) -> ArchiveSummary {
        let mut summary = ArchiveSummary {
            version: self.manifest.version,
            subscenes: self.scene.subscenes.len(),
            commands: 0,
            draws: 0,
            fonts: self.manifest.fonts.len(),
            images: self.manifest.images.len(),
        };
        for scene in self.stored_scenes() {
            summary.commands += scene.commands.len();
            summary.draws += scene
                .commands
                .iter()
                .filter(|command| matches!(command, CommandDto::Draw(_)))
                .count();
        }
        summary
    }

    /// Iterate over authored context annotations in stored command order, root first.
    ///
    /// Each item refers to a context push command. The archive can contain context
    /// annotations even when its drawing fails semantic validation.
    pub fn contexts(&self) -> impl Iterator<Item = ArchivedContext<'_>> {
        self.stored_scenes().enumerate().flat_map(|(index, scene)| {
            contextual_commands(scene).filter_map(
                move |(command_index, parent_command_index, command)| {
                    let CommandDto::PushContext(context) = command else {
                        return None;
                    };
                    Some(ArchivedContext {
                        subscene: index.checked_sub(1),
                        command_index,
                        parent_command_index,
                        context: context.as_ref(),
                    })
                },
            )
        })
    }

    /// Inspect mask uses in command order, root first, without reconstructing the drawing.
    ///
    /// Each stored group is visited once, including groups inside mask and pattern scenes.
    pub fn masks(&self) -> impl Iterator<Item = ArchivedMask> + '_ {
        self.stored_commands()
            .filter_map(|(subscene, command_index, command)| {
                let CommandDto::PushGroup(group) = command else {
                    return None;
                };
                let mask = group.mask.as_ref()?;
                Some(ArchivedMask {
                    subscene,
                    command_index,
                    mask_subscene: mask.scene.0,
                    mode: mask.mode.into(),
                    transform: mask.transform,
                })
            })
    }

    fn stored_commands(&self) -> impl Iterator<Item = (Option<usize>, usize, &CommandDto)> {
        self.stored_scenes().enumerate().flat_map(|(index, scene)| {
            scene
                .commands
                .iter()
                .enumerate()
                .map(move |(i, cmd)| (index.checked_sub(1), i, cmd))
        })
    }

    fn stored_scenes(&self) -> impl Iterator<Item = &SerializableScene> {
        core::iter::once(&self.scene.root).chain(&self.scene.subscenes)
    }
}

/// A stored draw. Locations and context links are local to one scene definition.
#[non_exhaustive]
#[derive(Debug)]
pub struct ArchivedDraw<'a> {
    /// Zero-based subscene index, or `None` for the root.
    pub subscene: Option<usize>,
    /// Zero-based index counting all commands in this scene.
    pub command_index: usize,
    /// Zero-based index counting only draws in this scene.
    pub draw_index: usize,
    /// Innermost active context push in this scene, if any. See [`SceneArchive::contexts`].
    pub context_command_index: Option<usize>,
    /// Draw-specific operands.
    pub kind: ArchivedDrawKind<'a>,
    /// Local-to-scene transform.
    pub transform: Affine,
    /// Paint source, including the color for a blurred rectangle.
    pub brush: ArchivedBrush<'a>,
    /// Additional brush transform, if present.
    pub brush_transform: Option<Affine>,
    /// Edge coverage setting for shapes and glyphs.
    pub anti_aliasing: Option<AntiAliasing>,
    /// Compositing applied by this draw, before enclosing groups.
    pub composite: Composite,
}

/// Operands for a stored draw, with large payloads borrowed or summarized.
#[derive(Debug)]
pub enum ArchivedDrawKind<'a> {
    /// Filled geometry.
    Fill {
        /// Local geometry.
        shape: GeometryRef<'a>,
        /// Path interior rule.
        fill_rule: Fill,
    },
    /// Stroked geometry.
    Stroke {
        /// Local geometry.
        shape: GeometryRef<'a>,
        /// Authored stroke parameters.
        stroke: &'a Stroke,
    },
    /// A sequence of positioned glyphs.
    GlyphRun {
        /// Font resource in this archive.
        font_id: u32,
        /// Optional plaintext and shaping map, in logical order.
        /// Check the mapping against the glyph count before using it.
        source_text: Option<&'a imaging::GlyphText>,
        /// Original collection face, before any stored face override.
        face_index: u32,
        /// Number of positioned glyphs.
        glyph_count: usize,
        /// Authored font size.
        font_size: f32,
        /// Additional per-glyph transform.
        glyph_transform: Option<Affine>,
        /// Glyph outline treatment.
        style: GlyphStyle<&'a Stroke>,
        /// Requested alignment to the pixel grid.
        pixel_snap: GlyphPixelSnap,
    },
    /// Blurred rounded rectangle.
    BlurredRoundedRect {
        /// Local unblurred rectangle.
        rect: Rect,
        /// Corner radius.
        radius: f64,
        /// Blur standard deviation.
        std_dev: f64,
    },
}

/// A stored brush with archive-local resource references.
#[derive(Clone, Copy, Debug)]
pub enum ArchivedBrush<'a> {
    /// Solid color.
    Solid(Color),
    /// Gradient definition.
    Gradient(&'a Gradient),
    /// Sampled image.
    Image {
        /// Image resource in this archive.
        image_id: u32,
        /// Sampling parameters.
        sampler: ImageSampler,
    },
    /// Repeated scene.
    Pattern {
        /// Index of the scene supplying the pattern.
        subscene: u32,
        /// Repeating tile in pattern coordinates.
        tile: Rect,
    },
}

/// Manifest metadata for one resource, without its payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ArchivedResource<'a> {
    /// Archive-local ID within this resource kind.
    pub id: u32,
    /// Font or image metadata.
    pub kind: ArchivedResourceKind,
    /// Entry path in the archive.
    pub path: &'a str,
    /// Length of the font or decoded pixel data in bytes.
    pub bytes: usize,
    /// SHA-256 of the font or decoded pixel data, in hexadecimal.
    pub sha256: &'a str,
}

/// Resource-specific details from the manifest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchivedResourceKind {
    /// Font bytes, possibly a collection.
    Font {
        /// Face to use instead of the authored face index, if overridden.
        stored_face: Option<u32>,
    },
    /// Decoded image properties.
    Image {
        /// Pixel width.
        width: u32,
        /// Pixel height.
        height: u32,
        /// Channel layout.
        format: ImageFormat,
        /// Alpha representation.
        alpha_type: ImageAlphaType,
    },
}

impl SceneArchive {
    /// Visit each stored draw once, root first, without rebuilding or validating the scene.
    ///
    /// A shared mask or pattern is listed once regardless of its number of uses.
    /// Context links stay within that definition and exclude contexts at use sites.
    pub fn draws(&self) -> impl Iterator<Item = ArchivedDraw<'_>> {
        self.stored_scenes().enumerate().flat_map(|(index, scene)| {
            contextual_commands(scene)
                .filter_map(|(command_index, context, command)| match command {
                    CommandDto::Draw(draw) => Some((command_index, context, draw)),
                    _ => None,
                })
                .enumerate()
                .map(move |(draw_index, (command_index, context, draw))| {
                    archived_draw(
                        index.checked_sub(1),
                        command_index,
                        draw_index,
                        context,
                        draw,
                    )
                })
        })
    }

    /// Iterate over the manifest's fonts, then images, in stored order.
    pub fn resources(&self) -> impl Iterator<Item = ArchivedResource<'_>> {
        let fonts = self.manifest.fonts.iter().map(|f| {
            resource(
                &f.entry,
                ArchivedResourceKind::Font {
                    stored_face: f.stored_face,
                },
            )
        });
        let images = self.manifest.images.iter().map(|i| {
            resource(
                &i.entry,
                ArchivedResourceKind::Image {
                    width: i.width,
                    height: i.height,
                    format: i.format,
                    alpha_type: i.alpha_type,
                },
            )
        });
        fonts.chain(images)
    }
}

// Keep scopes local to the definition even when a malformed drawing leaves one open.
fn contextual_commands(
    scene: &SerializableScene,
) -> impl Iterator<Item = (usize, Option<usize>, &CommandDto)> {
    let mut stack = Vec::new();
    scene
        .commands
        .iter()
        .enumerate()
        .map(move |(index, command)| {
            let parent = stack.last().copied();
            match command {
                CommandDto::PushContext(_) => stack.push(index),
                CommandDto::PopContext => {
                    stack.pop();
                }
                _ => {}
            }
            (index, parent, command)
        })
}

fn archived_draw(
    subscene: Option<usize>,
    command_index: usize,
    draw_index: usize,
    context_command_index: Option<usize>,
    draw: &DrawDto,
) -> ArchivedDraw<'_> {
    let (kind, transform, brush, brush_transform, aliased, composite) = match draw {
        DrawDto::Fill {
            transform,
            fill_rule,
            brush,
            brush_transform,
            aliased,
            shape,
            composite,
        } => (
            ArchivedDrawKind::Fill {
                shape: shape.into(),
                fill_rule: *fill_rule,
            },
            *transform,
            brush.into(),
            *brush_transform,
            Some(*aliased),
            *composite,
        ),
        DrawDto::Stroke {
            transform,
            stroke,
            brush,
            brush_transform,
            aliased,
            shape,
            composite,
        } => (
            ArchivedDrawKind::Stroke {
                shape: shape.into(),
                stroke,
            },
            *transform,
            brush.into(),
            *brush_transform,
            Some(*aliased),
            *composite,
        ),
        DrawDto::GlyphRun(run) => (
            ArchivedDrawKind::GlyphRun {
                font_id: run.font.resource_id.0,
                source_text: run.source_text.as_ref().map(|t| &t.0),
                face_index: run.font.index,
                glyph_count: run.glyphs.len(),
                font_size: run.font_size,
                glyph_transform: run.glyph_transform,
                pixel_snap: run.pixel_snap.into(),
                style: match &run.style {
                    GlyphStyleDto::Fill => GlyphStyle::Fill,
                    GlyphStyleDto::Stroke(s) => GlyphStyle::Stroke(s),
                },
            },
            run.transform,
            (&run.brush).into(),
            run.brush_transform,
            Some(run.aliased),
            run.composite,
        ),
        DrawDto::BlurredRoundedRect(r) => (
            ArchivedDrawKind::BlurredRoundedRect {
                rect: r.rect,
                radius: r.radius,
                std_dev: r.std_dev,
            },
            r.transform,
            ArchivedBrush::Solid(r.color),
            None,
            None,
            r.composite,
        ),
    };
    ArchivedDraw {
        subscene,
        command_index,
        draw_index,
        context_command_index,
        kind,
        transform,
        brush,
        brush_transform,
        anti_aliasing: aliased.map(crate::decode_anti_aliasing),
        composite: composite.into(),
    }
}

fn resource(entry: &ResourceEntry, kind: ArchivedResourceKind) -> ArchivedResource<'_> {
    ArchivedResource {
        id: entry.id.0,
        kind,
        path: &entry.path,
        bytes: entry.size,
        sha256: &entry.sha256_hash,
    }
}

impl<'a> From<&'a GeometryDto> for GeometryRef<'a> {
    fn from(value: &'a GeometryDto) -> Self {
        match value {
            GeometryDto::Rect(rect) => Self::Rect(*rect),
            GeometryDto::RoundedRect(rect) => Self::RoundedRect(*rect),
            GeometryDto::Path(path) => Self::Path(path),
        }
    }
}

impl<'a> From<&'a SerializableBrush> for ArchivedBrush<'a> {
    fn from(brush: &'a SerializableBrush) -> Self {
        match brush {
            SerializableBrush::Solid(color) => Self::Solid(*color),
            SerializableBrush::Gradient(gradient) => Self::Gradient(gradient),
            SerializableBrush::Image(image) => Self::Image {
                image_id: image.image.0,
                sampler: image.sampler,
            },
            SerializableBrush::Pattern { scene, tile } => Self::Pattern {
                subscene: scene.0,
                tile: *tile,
            },
        }
    }
}
