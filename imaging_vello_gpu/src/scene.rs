// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use std::collections::HashMap;
use std::sync::Arc;
use vello_common::TextureId;

use imaging_wgpu::TextureTargetError;

use crate::Error;
use crate::image_registry::ImageTexture;

/// An encoded Vello GPU scene that keeps its uploaded images alive.
///
/// Scenes recorded with a renderer must be rendered by that same renderer. Cache eviction
/// and clearing do not release images while a scene still references them.
#[derive(Debug)]
pub struct VelloGpuScene {
    pub(crate) native: vello_gpu::Scene,
    pub(crate) level: vello_gpu::Level,
    pub(crate) masks: Vec<crate::luminance::LuminanceMask>,
    pub(crate) images: HashMap<TextureId, Arc<ImageTexture>>,
    pub(crate) renderer: Option<Arc<()>>,
}

impl VelloGpuScene {
    /// Create an empty scene with the given viewport dimensions.
    ///
    /// Returns [`Error::Target`] if either axis exceeds `u16::MAX`.
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        Self::new_with_level(width, height, vello_gpu::RenderSettings::default().level())
    }

    /// Create an empty scene using a specific SIMD level for recording.
    ///
    /// Returns [`Error::Target`] if either axis exceeds `u16::MAX`.
    pub fn new_with_level(width: u32, height: u32, level: vello_gpu::Level) -> Result<Self, Error> {
        let (width, height) = checked_size(width, height)?;
        Ok(Self {
            native: vello_gpu::Scene::new_with(width, height, level),
            images: HashMap::new(),
            masks: Vec::new(),
            level,
            renderer: None,
        })
    }

    /// Remove all drawing commands and release their image references.
    pub fn reset(&mut self) {
        self.native.reset();
        self.images.clear();
        self.masks.clear();
        self.renderer = None;
    }

    /// Clear the scene and change its viewport dimensions.
    ///
    /// If either axis exceeds `u16::MAX`, returns [`Error::Target`]
    /// and leaves the scene unchanged.
    pub fn reset_and_resize(&mut self, width: u32, height: u32) -> Result<(), Error> {
        let (width, height) = checked_size(width, height)?;
        self.native.reset_with(vello_gpu::ResetOptions {
            size: Some((width, height)),
            shrink: false,
        });
        self.images.clear();
        self.masks.clear();
        self.renderer = None;
        Ok(())
    }

    /// Return the viewport width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        u32::from(self.native.width())
    }

    /// Return the viewport height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        u32::from(self.native.height())
    }

    /// Borrow the underlying native scene without releasing its image references.
    ///
    /// Use [`crate::VelloGpuRenderer`] to render the scene with its retained image bindings.
    #[must_use]
    pub fn native(&self) -> &vello_gpu::Scene {
        &self.native
    }
}

fn checked_size(width: u32, height: u32) -> Result<(u16, u16), Error> {
    Ok((
        u16::try_from(width).map_err(|_| Error::Target(TextureTargetError::DimensionsTooLarge))?,
        u16::try_from(height).map_err(|_| Error::Target(TextureTargetError::DimensionsTooLarge))?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_resize_preserves_scene() {
        let mut scene = VelloGpuScene::new(8_u32, 6_u32).unwrap();
        scene.renderer = Some(Arc::new(()));
        assert!(matches!(
            VelloGpuScene::new(u32::MAX, 1),
            Err(Error::Target(TextureTargetError::DimensionsTooLarge))
        ));
        assert!(matches!(
            scene.reset_and_resize(1, 65536),
            Err(Error::Target(TextureTargetError::DimensionsTooLarge))
        ));
        assert_eq!((scene.width(), scene.height()), (8, 6));
        assert!(scene.renderer.is_some());
        scene.reset_and_resize(4, 3).unwrap();
        assert!(scene.renderer.is_none());
        assert_eq!((scene.width(), scene.height()), (4, 3));
    }
}
