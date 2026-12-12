// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use skia_safe as sk;

use super::caches::{SkiaCaches, SkiaConfig};
use super::sinks::SkCanvasSink;
use super::target::{read_surface_into_target, supported_image_formats};
use crate::{Error, SceneRenderError};
use imaging::RgbaImage;
use imaging::record::{Scene, replay};
use imaging::render::{
    ImageBufferFormat, ImageBufferTarget, ImageRenderer, ImageRendererError, ImageTargetError,
    RenderContentError, RenderSource, RenderUnsupportedError,
};

/// Renderer that executes `imaging` commands using a Skia raster surface.
#[derive(Debug)]
pub struct SkiaCpuRenderer {
    pub(super) surface: sk::Surface,
    width: i32,
    height: i32,
    tolerance: f64,
    pub(super) caches: SkiaCaches,
}

impl Default for SkiaCpuRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl SkiaCpuRenderer {
    fn checked_size(width: u32, height: u32) -> Result<(i32, i32), Error> {
        let width = i32::try_from(width).map_err(|_| Error::Internal("render width too large"))?;
        let height =
            i32::try_from(height).map_err(|_| Error::Internal("render height too large"))?;
        Ok((width, height))
    }

    fn create_surface(width: i32, height: i32) -> sk::Surface {
        // Use an explicit RGBA8888 premultiplied raster surface. Many blend modes are defined in
        // premultiplied space, and it also matches Skia's typical raster backend behavior.
        //
        // Note: we still export unpremultiplied RGBA8 from `read_rgba8()`.
        let info = sk::ImageInfo::new(
            (width, height),
            sk::ColorType::RGBA8888,
            sk::AlphaType::Premul,
            None,
        );
        sk::surfaces::raster(&info, None, None).expect("create skia raster RGBA8888/premul surface")
    }

    /// Create a renderer.
    pub fn new() -> Self {
        Self::new_with_config(SkiaConfig::new())
    }

    /// Create a renderer using the provided shared caches and cache budgets.
    pub fn new_with_config(config: SkiaConfig) -> Self {
        config.cache_config.apply();
        config
            .caches
            .set_image_cache_total_bytes_limit(config.cache_config.image_cache_total_bytes_limit);
        let surface = Self::create_surface(1, 1);
        Self {
            surface,
            width: 1,
            height: 1,
            tolerance: 0.1,
            caches: config.caches,
        }
    }

    /// Set the tolerance used when converting shapes to paths.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.tolerance = tolerance;
    }

    /// Drop any realized image resources cached by the renderer.
    pub fn clear_cached_images(&mut self) {
        self.caches.image_cache().borrow_mut().clear();
    }

    /// Drop all renderer-local caches, including shared font state.
    pub fn clear_caches(&mut self) {
        self.caches.clear();
    }

    pub(super) fn resize(&mut self, width: i32, height: i32) {
        if self.width == width && self.height == height {
            return;
        }

        self.surface = Self::create_surface(width, height);
        self.width = width;
        self.height = height;
    }

    fn reset(&mut self) {
        let canvas = self.surface.canvas();
        canvas.restore_to_count(1);
        canvas.reset_matrix();
        canvas.clear(sk::Color::TRANSPARENT);
    }

    /// Render a recorded scene into an RGBA8 image (unpremultiplied).
    ///
    /// Backend command failures include authored scopes, including those in masked groups,
    /// masks, and filter image scenes. Validation carries its own context in
    /// [`Error::InvalidSource`]. Image readback errors have no authored context.
    pub fn render_scene_into(
        &mut self,
        scene: &Scene,
        width: u16,
        height: u16,
        image: &mut RgbaImage,
    ) -> Result<(), SceneRenderError> {
        scene.validate().map_err(Error::InvalidSource)?;
        self.resize(i32::from(width), i32::from(height));
        self.reset();
        let mut sink = SkCanvasSink::new_with_caches(
            self.surface.canvas(),
            Some(self.caches.image_cache()),
            self.caches.font_cache(),
        );
        sink.set_tolerance(self.tolerance);
        sink.enable_context_trace();
        replay(scene, &mut sink);
        sink.finish().map_err(|error| SceneRenderError {
            error,
            contexts: sink.take_failure_contexts().unwrap_or_default(),
        })?;
        self.read_into_target(ImageBufferTarget::from_rgba_image(image))
            .map_err(SceneRenderError::from)
    }

    /// Render a recorded scene and return an RGBA8 image (unpremultiplied).
    ///
    /// Reports authored scopes on backend command failures, as in [`Self::render_scene_into`].
    pub fn render_scene(
        &mut self,
        scene: &Scene,
        width: u16,
        height: u16,
    ) -> Result<RgbaImage, SceneRenderError> {
        let mut image = RgbaImage::new(u32::from(width), u32::from(height));
        self.render_scene_into(scene, width, height, &mut image)?;
        Ok(image)
    }

    /// Render a native [`skia_safe::Picture`] into an RGBA8 image (unpremultiplied).
    pub fn render_picture_into(
        &mut self,
        picture: &sk::Picture,
        width: u16,
        height: u16,
        image: &mut RgbaImage,
    ) -> Result<(), Error> {
        self.resize(i32::from(width), i32::from(height));
        self.reset();
        self.surface.canvas().draw_picture(picture, None, None);
        self.read_into_target(ImageBufferTarget::from_rgba_image(image))
    }

    /// Render a native [`skia_safe::Picture`] and return an RGBA8 image (unpremultiplied).
    pub fn render_picture(
        &mut self,
        picture: &sk::Picture,
        width: u16,
        height: u16,
    ) -> Result<RgbaImage, Error> {
        let mut image = RgbaImage::new(u32::from(width), u32::from(height));
        self.render_picture_into(picture, width, height, &mut image)?;
        Ok(image)
    }

    pub(super) fn read_into_target(&mut self, target: ImageBufferTarget<'_>) -> Result<(), Error> {
        read_surface_into_target(&mut self.surface, target)
    }
}

impl ImageRenderer for SkiaCpuRenderer {
    fn supported_image_formats(&self) -> Vec<ImageBufferFormat> {
        supported_image_formats()
    }

    fn render_source_into(
        &mut self,
        source: &mut dyn RenderSource,
        target: ImageBufferTarget<'_>,
    ) -> Result<(), ImageRendererError> {
        let (width, height) =
            Self::checked_size(target.width, target.height).map_err(map_image_renderer_error)?;
        source
            .validate()
            .map_err(Error::InvalidSource)
            .map_err(map_image_renderer_error)?;
        self.resize(width, height);
        self.reset();
        let mut sink = SkCanvasSink::new_with_caches(
            self.surface.canvas(),
            Some(self.caches.image_cache()),
            self.caches.font_cache(),
        );
        sink.set_tolerance(self.tolerance);
        source
            .paint_after_validation(&mut sink)
            .map_err(Error::InvalidSource)
            .map_err(map_image_renderer_error)?;
        sink.finish().map_err(map_image_renderer_error)?;
        self.read_into_target(target)
            .map_err(map_image_renderer_error)
    }
}

pub(super) fn map_image_renderer_error(error: Error) -> ImageRendererError {
    match error {
        Error::InvalidSource(error) => {
            ImageRendererError::Content(RenderContentError::InvalidSource(error))
        }
        Error::UnsupportedExternalImage => {
            ImageRendererError::Unsupported(RenderUnsupportedError::ExternalImage)
        }
        Error::UnsupportedBackdropFilter => {
            ImageRendererError::Unsupported(RenderUnsupportedError::BackdropFilter)
        }
        Error::UnsupportedFilter => ImageRendererError::Unsupported(RenderUnsupportedError::Filter),
        Error::UnsupportedGlyphTransform => {
            ImageRendererError::Unsupported(RenderUnsupportedError::Glyph)
        }
        Error::InvalidFontData => ImageRendererError::Content(RenderContentError::InvalidFontData),
        Error::InvalidGlyphId => ImageRendererError::Content(RenderContentError::InvalidGlyphId),
        #[cfg(feature = "gpu")]
        Error::UnsupportedGpuTextureFormat | Error::UnsupportedImageTargetFormat => {
            ImageRendererError::Target(ImageTargetError::UnsupportedTargetFormat)
        }
        #[cfg(feature = "gpu")]
        Error::InvalidGpuTextureTarget(message) => {
            ImageRendererError::Target(ImageTargetError::InvalidTarget(message))
        }
        Error::Internal("image target dimensions do not match renderer output") => {
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target dimensions do not match renderer output",
            ))
        }
        Error::Internal("image target row stride is too small") => {
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target row stride is smaller than the rendered width",
            ))
        }
        Error::Internal("image target buffer is too small") => {
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        }
        Error::Internal("render width too large" | "render height too large") => {
            ImageRendererError::Target(ImageTargetError::DimensionsTooLarge)
        }
        other => ImageRendererError::backend(other),
    }
}
