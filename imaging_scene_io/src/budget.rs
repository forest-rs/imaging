// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::io::{Read, Seek};
use zip::ZipArchive;

use crate::SceneArchiveError;

// Count the expanded ZIP entries and the raster pixels decoded from any PNG resources.
pub(super) const MAX_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

pub(super) struct ArchiveBudget {
    limit: u64,
    remaining: u64,
}

impl ArchiveBudget {
    pub(super) fn new(limit: u64) -> Self {
        Self {
            limit,
            remaining: limit,
        }
    }

    pub(super) fn charge(&mut self, bytes: u64) -> Result<(), SceneArchiveError> {
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .ok_or(SceneArchiveError::ArchiveTooLarge { limit: self.limit })?;
        Ok(())
    }

    pub(super) fn read_entry<R: Read + Seek>(
        &mut self,
        zip: &mut ZipArchive<R>,
        path: &str,
        expected_size: Option<u64>,
    ) -> Result<Vec<u8>, SceneArchiveError> {
        let file = zip.by_name(path)?;
        let size = file.size();
        if expected_size.is_some_and(|expected| size != expected) {
            return Err(SceneArchiveError::ResourceSizeMismatch { path: path.into() });
        }

        self.charge(size)?;
        let mut bytes = Vec::new();
        file.take(size.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 != size {
            return Err(SceneArchiveError::ResourceSizeMismatch { path: path.into() });
        }

        Ok(bytes)
    }
}
