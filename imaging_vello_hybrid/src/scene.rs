// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::sync::Arc;
use vello_common::TextureId;

use crate::image_registry::ImageTexture;

/// An encoded hybrid scene that keeps its uploaded images alive.
///
/// Scenes recorded with a renderer must be rendered by that same renderer. Cache eviction
/// and clearing do not release images while a scene still references them.
#[derive(Debug)]
pub struct VelloHybridScene {
    pub(crate) native: vello_gpu::Scene,
    pub(crate) level: vello_gpu::Level,
    pub(crate) masks: Vec<crate::luminance::LuminanceMask>,
    pub(crate) images: HashMap<TextureId, Arc<ImageTexture>>,
    pub(crate) renderer: Option<Arc<()>>,
}

impl VelloHybridScene {
    /// Create an empty scene with the given viewport dimensions.
    #[must_use]
    pub fn new(width: u16, height: u16) -> Self {
        Self::new_with_level(width, height, vello_gpu::RenderSettings::default().level())
    }

    /// Create an empty scene using a specific SIMD level for recording.
    #[must_use]
    pub fn new_with_level(width: u16, height: u16, level: vello_gpu::Level) -> Self {
        Self {
            native: vello_gpu::Scene::new_with(width, height, level),
            images: HashMap::new(),
            masks: Vec::new(),
            level,
            renderer: None,
        }
    }

    /// Remove all drawing commands and release their image references.
    pub fn reset(&mut self) {
        self.native.reset();
        self.images.clear();
        self.masks.clear();
        self.renderer = None;
    }

    /// Clear the scene and change its viewport dimensions.
    pub fn reset_and_resize(&mut self, width: u16, height: u16) {
        self.native.reset_with(vello_gpu::ResetOptions {
            size: Some((width, height)),
            shrink: false,
        });
        self.images.clear();
        self.masks.clear();
        self.renderer = None;
    }

    /// Return the viewport width in pixels.
    #[must_use]
    pub fn width(&self) -> u16 {
        self.native.width()
    }

    /// Return the viewport height in pixels.
    #[must_use]
    pub fn height(&self) -> u16 {
        self.native.height()
    }

    /// Borrow the underlying native scene without releasing its image references.
    ///
    /// Use [`crate::VelloHybridRenderer`] to render the scene with its retained image bindings.
    #[must_use]
    pub fn native(&self) -> &vello_gpu::Scene {
        &self.native
    }
}
