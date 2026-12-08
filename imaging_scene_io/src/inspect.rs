// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::ContextRef;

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
        self.stored_scenes()
            .enumerate()
            .flat_map(|(scene_index, scene)| {
                scene
                    .commands
                    .iter()
                    .enumerate()
                    .filter_map(move |(command_index, command)| match command {
                        CommandDto::PushContext(context) => Some(ArchivedContext {
                            subscene: scene_index.checked_sub(1),
                            command_index,
                            context: context.as_ref(),
                        }),
                        _ => None,
                    })
            })
    }

    fn stored_scenes(&self) -> impl Iterator<Item = &SerializableScene> {
        core::iter::once(&self.scene.root).chain(&self.scene.subscenes)
    }
}
