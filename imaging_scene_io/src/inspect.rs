// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::{ContextRef, MaskMode, kurbo::Affine};

use crate::SceneArchive;
use crate::format::{CommandDto, SerializableScene};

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
        self.stored_commands()
            .filter_map(|(subscene, command_index, command)| {
                let CommandDto::PushContext(context) = command else {
                    return None;
                };
                Some(ArchivedContext {
                    subscene,
                    command_index,
                    context: context.as_ref(),
                })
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
