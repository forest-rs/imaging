// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::filters::BlurredRRectCacheMap;
use super::images::{ImageCacheMap, ScaledImageCacheMap};
use super::layers::{CachedMask, GroupFrame, Layer};
use super::pixels::{unpremultiply_channel, usize_from_u32};
use super::text::{GlyphCacheMap, should_retain_glyph_entry};
use crate::{Error, FxHashMap, Result};
use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;
use imaging::RgbaImage;
use imaging::record::Scene;
use imaging::render::{
    ImageBufferFormat, ImageBufferTarget, ImageRenderer, ImageRendererError, ImageTargetError,
    RenderContentError, RenderSource, RenderUnsupportedError,
};
use kurbo::Affine;
#[cfg(feature = "std")]
use std::time::Instant;
use swash::scale::ScaleContext;

/// Byte channel ordering for caller-owned CPU targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuBufferChannelOrder {
    /// RGBA8 byte order.
    Rgba8,
    /// BGRA8 byte order.
    Bgra8,
}

/// Alpha encoding for caller-owned CPU targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CpuBufferAlphaMode {
    /// Output alpha is forced opaque.
    Opaque,
    /// Output bytes retain premultiplied alpha.
    Premultiplied,
}

/// Pixel format description for caller-owned CPU targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuBufferFormat {
    /// Byte channel ordering.
    pub channel_order: CpuBufferChannelOrder,
    /// Alpha encoding.
    pub alpha_mode: CpuBufferAlphaMode,
}

impl CpuBufferFormat {
    /// Packed opaque `RGBA8`.
    pub const RGBA8_OPAQUE: Self = Self {
        channel_order: CpuBufferChannelOrder::Rgba8,
        alpha_mode: CpuBufferAlphaMode::Opaque,
    };

    /// Packed opaque `BGRA8`.
    pub const BGRA8_OPAQUE: Self = Self {
        channel_order: CpuBufferChannelOrder::Bgra8,
        alpha_mode: CpuBufferAlphaMode::Opaque,
    };
}

/// Metadata used to validate whether a caller-owned CPU target is supported.
#[derive(Clone, Copy, Debug)]
pub struct CpuBufferTargetInfo {
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// Row stride in bytes.
    pub bytes_per_row: usize,
    /// Target pixel format.
    pub format: CpuBufferFormat,
}

/// Borrowed caller-owned CPU pixel target.
#[derive(Debug)]
pub struct CpuBufferTarget<'a> {
    /// Pixel storage.
    pub buffer: &'a mut [u8],
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// Row stride in bytes.
    pub bytes_per_row: usize,
    /// Target pixel format.
    pub format: CpuBufferFormat,
}

pub(super) struct RendererCaches {
    pub(super) image_cache: ImageCacheMap,
    pub(super) scaled_image_cache: ScaledImageCacheMap,
    pub(super) blurred_rrect_cache: BlurredRRectCacheMap,
    // The `u32` is a color encoded as a u32 so that it is hashable and eq.
    pub(super) glyph_cache: GlyphCacheMap,
    pub(super) scale_context: ScaleContext,
}

impl RendererCaches {
    pub(super) fn new() -> Self {
        Self {
            image_cache: FxHashMap::default(),
            scaled_image_cache: FxHashMap::default(),
            blurred_rrect_cache: FxHashMap::default(),
            glyph_cache: FxHashMap::default(),
            scale_context: ScaleContext::new(),
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
pub(super) struct CacheColor(pub(super) bool);

/// CPU renderer for the `imaging` command stream.
pub struct TinySkiaRenderer {
    pub(super) caches: RendererCaches,
    pub(super) cache_color: CacheColor,
}

/// Short-lived render session that owns per-frame layers and clip/group state.
pub struct TinySkiaRender<'renderer, 'target> {
    pub(super) caches: &'renderer mut RendererCaches,
    pub(super) cache_color: CacheColor,
    cache_color_out: &'renderer mut CacheColor,
    pub(super) transform: Affine,
    pub(super) error: Option<Error>,
    pub(super) brushes: imaging::render::RasterBrushCache,
    pub(super) mask_cache: VecDeque<CachedMask>,
    pub(super) layers: Vec<Layer<'target>>,
    pub(super) group_frames: Vec<GroupFrame>,
    #[cfg(feature = "std")]
    pub(super) graph_group: Option<crate::filter_graph::GraphGroup>,
}

impl core::fmt::Debug for TinySkiaRenderer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TinySkiaRenderer").finish_non_exhaustive()
    }
}

impl core::fmt::Debug for TinySkiaRender<'_, '_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TinySkiaRender").finish_non_exhaustive()
    }
}

impl<'renderer, 'target> TinySkiaRender<'renderer, 'target> {
    pub(super) fn new(renderer: &'renderer mut TinySkiaRenderer, root: Layer<'target>) -> Self {
        let TinySkiaRenderer {
            caches,
            cache_color,
        } = renderer;
        let cache_color_value = *cache_color;
        Self {
            caches,
            cache_color: cache_color_value,
            cache_color_out: cache_color,
            transform: Affine::IDENTITY,
            error: None,
            brushes: imaging::render::RasterBrushCache::default(),
            mask_cache: VecDeque::new(),
            layers: vec![root],
            group_frames: Vec::new(),
            #[cfg(feature = "std")]
            graph_group: None,
        }
    }

    /// Create a render session bound directly to a caller-provided buffer.
    pub fn new_target(
        renderer: &'renderer mut TinySkiaRenderer,
        target: CpuBufferTarget<'target>,
    ) -> Result<Self> {
        imaging::render::validate_rgba8_size(target.width, target.height).map_err(Error::Target)?;
        if target.format == CpuBufferFormat::RGBA8_OPAQUE
            && target.bytes_per_row == target.width as usize * 4
        {
            let mut inner = Self::new(
                renderer,
                Layer::new_root_borrowed(target.buffer, target.width, target.height)?,
            );
            inner.clear_root_layer();
            return Ok(inner);
        }

        Err(Error::UnsupportedTargetFormat)
    }
}

impl TinySkiaRenderer {
    /// Create the default CPU renderer.
    #[must_use]
    pub fn new() -> Self {
        Self {
            caches: RendererCaches::new(),
            cache_color: CacheColor(false),
        }
    }

    /// Validate the intended frame size and create a renderer. The first render
    /// allocates the pixels, and subsequent frames can use different sizes.
    pub fn new_with_size(width: u32, height: u32) -> Result<Self> {
        imaging::render::validate_rgba8_size(width, height).map_err(Error::Target)?;
        Ok(Self::new())
    }

    /// Create a render session backed by an internal tiny-skia pixmap.
    pub fn begin(&mut self, width: u32, height: u32) -> Result<TinySkiaRender<'_, 'static>> {
        imaging::render::validate_rgba8_size(width, height).map_err(Error::Target)?;
        let mut render = TinySkiaRender::new(self, Layer::new_root(width, height)?);
        render.clear_root_layer();
        Ok(render)
    }

    /// Create a render session bound directly to a caller-provided buffer.
    pub fn begin_target<'target>(
        &mut self,
        target: CpuBufferTarget<'target>,
    ) -> Result<TinySkiaRender<'_, 'target>> {
        TinySkiaRender::new_target(self, target)
    }
}

impl Default for TinySkiaRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl TinySkiaRenderer {
    /// Render any [`RenderSource`] into a caller-provided image buffer.
    pub fn render_source_into<S: RenderSource + ?Sized>(
        &mut self,
        source: &mut S,
        width: u32,
        height: u32,
        image: &mut RgbaImage,
    ) -> Result<()> {
        source.validate().map_err(Error::InvalidSource)?;
        let mut render = self.begin(width, height)?;
        source
            .paint_after_validation(&mut render)
            .map_err(Error::InvalidSource)?;
        if let Some(error) = render.error.take() {
            return Err(error);
        }
        image.resize(width, height);
        render
            .finish_into_rgba8(image.data.as_mut_slice(), usize_from_u32(width) * 4)
            .ok_or(Error::Internal(
                "tiny-skia image backend did not produce an image",
            ))
    }

    /// Render any [`RenderSource`] and return a newly allocated image.
    pub fn render_source<S: RenderSource + ?Sized>(
        &mut self,
        source: &mut S,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage> {
        let mut image = RgbaImage::new(0, 0);
        self.render_source_into(source, width, height, &mut image)?;
        Ok(image)
    }

    /// Render a recorded scene into an RGBA8 image (unpremultiplied alpha).
    pub fn render_scene_into(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
        image: &mut RgbaImage,
    ) -> Result<()> {
        let mut source = scene;
        self.render_source_into(&mut source, width, height, image)
    }

    /// Render a recorded scene and return an RGBA8 image (unpremultiplied alpha).
    pub fn render_scene(&mut self, scene: &Scene, width: u32, height: u32) -> Result<RgbaImage> {
        let mut source = scene;
        self.render_source(&mut source, width, height)
    }
}

impl ImageRenderer for TinySkiaRenderer {
    fn supported_image_formats(&self) -> Vec<ImageBufferFormat> {
        vec![ImageBufferFormat::Rgba8Unorm]
    }

    fn render_source_into(
        &mut self,
        source: &mut dyn RenderSource,
        target: ImageBufferTarget<'_>,
    ) -> Result<(), ImageRendererError> {
        if target.format != ImageBufferFormat::Rgba8Unorm {
            return Err(ImageRendererError::Target(
                ImageTargetError::UnsupportedTargetFormat,
            ));
        }
        source
            .validate()
            .map_err(Error::InvalidSource)
            .map_err(map_image_renderer_error)?;
        imaging::render::validate_rgba8_size(target.width, target.height)
            .map_err(ImageRendererError::Target)?;
        let width_bytes = usize_from_u32(target.width) * 4;
        if target.bytes_per_row < width_bytes {
            return Err(ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target row stride is smaller than the rendered width",
            )));
        }
        let required_len = target
            .bytes_per_row
            .checked_mul(usize_from_u32(target.height))
            .ok_or(ImageRendererError::Target(
                ImageTargetError::InvalidTargetBuffer,
            ))?;
        if target.data.len() < required_len {
            return Err(ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target buffer is too small for the requested dimensions",
            )));
        }
        let mut render = self
            .begin(target.width, target.height)
            .map_err(map_image_renderer_error)?;
        source
            .paint_after_validation(&mut render)
            .map_err(Error::InvalidSource)
            .map_err(map_image_renderer_error)?;
        if let Some(error) = render.error.take() {
            return Err(map_image_renderer_error(error));
        }
        render
            .finish_into_rgba8(target.data, target.bytes_per_row)
            .ok_or(ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "tiny-skia image backend did not produce an image",
            )))
    }
}

fn map_image_renderer_error(error: Error) -> ImageRendererError {
    match error {
        Error::Target(error) => ImageRendererError::Target(error),
        Error::InvalidSource(error) => {
            ImageRendererError::Content(RenderContentError::InvalidSource(error))
        }
        Error::UnsupportedTargetFormat => {
            ImageRendererError::Target(ImageTargetError::UnsupportedTargetFormat)
        }
        Error::InvalidTargetBuffer => {
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        }
        Error::UnsupportedExternalImage => {
            ImageRendererError::Unsupported(RenderUnsupportedError::ExternalImage)
        }
        Error::Pattern(error) => error,
        Error::UnsupportedBackdropFilter => {
            ImageRendererError::Unsupported(RenderUnsupportedError::BackdropFilter)
        }
        Error::UnsupportedFilter => ImageRendererError::Unsupported(RenderUnsupportedError::Filter),
        other => ImageRendererError::backend(other),
    }
}

impl TinySkiaRenderer {
    /// Validate whether the renderer can draw directly into the provided target shape.
    pub fn supports_target_info(target: &CpuBufferTargetInfo) -> Result<()> {
        imaging::render::validate_rgba8_size(target.width, target.height).map_err(Error::Target)?;
        if target.format == CpuBufferFormat::RGBA8_OPAQUE
            && target.bytes_per_row == usize_from_u32(target.width) * 4
        {
            return Ok(());
        }
        Err(Error::UnsupportedTargetFormat)
    }

    /// Render any [`RenderSource`] directly into a caller-owned pixel buffer.
    ///
    /// A recorded scene is validated before clearing the buffer. A streaming source may have
    /// drawn part of its frame when a validation error is returned.
    pub fn render_source_into_target<S: RenderSource + ?Sized>(
        &mut self,
        source: &mut S,
        target: CpuBufferTarget<'_>,
    ) -> Result<()> {
        source.validate().map_err(Error::InvalidSource)?;
        let mut render = self.begin_target(target)?;
        source
            .paint_after_validation(&mut render)
            .map_err(Error::InvalidSource)?;
        if let Some(error) = render.error.take() {
            return Err(error);
        }
        render.finish_direct_rgba8_opaque().ok_or(Error::Internal(
            "tiny-skia bound target renderer did not produce a frame",
        ))
    }

    /// Render a recorded scene directly into a caller-owned pixel buffer.
    pub fn render_scene_into_target(
        &mut self,
        scene: &Scene,
        target: CpuBufferTarget<'_>,
    ) -> Result<()> {
        let mut source = scene;
        self.render_source_into_target(&mut source, target)
    }
}

impl<'renderer, 'target> TinySkiaRender<'renderer, 'target> {
    fn finish_into_rgba8(&mut self, dst: &mut [u8], bytes_per_row: usize) -> Option<()> {
        self.finish_into_unpremultiplied(dst, bytes_per_row, true)
    }

    fn finish_direct_rgba8_opaque(&mut self) -> Option<()> {
        self.finalize_frame();
        let (pixels, _) = self.layers[0].pixmap.data_mut().as_chunks_mut::<4>();
        for pixel in pixels {
            pixel[3] = 0xff;
        }
        Some(())
    }

    fn finalize_frame(&mut self) {
        self.caches
            .image_cache
            .retain(|_, (c, _)| *c == self.cache_color);
        self.caches
            .scaled_image_cache
            .retain(|_, (c, _)| *c == self.cache_color);
        self.caches
            .blurred_rrect_cache
            .retain(|_, (c, _)| *c == self.cache_color);
        #[cfg(feature = "std")]
        let now = Instant::now();
        self.caches.glyph_cache.retain(|_, entry| {
            should_retain_glyph_entry(
                entry,
                self.cache_color,
                #[cfg(feature = "std")]
                now,
            )
        });
        self.cache_color = CacheColor(!self.cache_color.0);
        *self.cache_color_out = self.cache_color;
    }

    fn finish_into_unpremultiplied(
        &mut self,
        dst: &mut [u8],
        bytes_per_row: usize,
        rgba: bool,
    ) -> Option<()> {
        self.finalize_frame();

        let pixmap = &self.layers[0].pixmap;
        let width = pixmap.width() as usize;
        let height = pixmap.height() as usize;
        if dst.len() < bytes_per_row.checked_mul(height)? || bytes_per_row < width * 4 {
            return None;
        }

        for (src_row, dst_row) in pixmap
            .data()
            .chunks_exact(width * 4)
            .zip(dst.chunks_exact_mut(bytes_per_row))
        {
            let (src_pixels, _) = src_row.as_chunks::<4>();
            let (dst_pixels, _) = dst_row[..width * 4].as_chunks_mut::<4>();
            for (src, out) in src_pixels.iter().zip(dst_pixels) {
                let alpha = src[3];
                let red = unpremultiply_channel(src[0], alpha);
                let green = unpremultiply_channel(src[1], alpha);
                let blue = unpremultiply_channel(src[2], alpha);
                if rgba {
                    out.copy_from_slice(&[red, green, blue, alpha]);
                } else {
                    out.copy_from_slice(&[blue, green, red, alpha]);
                }
            }
        }
        Some(())
    }
}
