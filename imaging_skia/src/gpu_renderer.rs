// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::ganesh::GaneshBackend;
use super::gpu_readback::{
    ReadbackError, ScratchTexture, read_texture_into, read_texture_into_target,
};
use imaging_wgpu::{TextureRenderer, TextureRendererError, TextureTargetError};
use skia_safe as sk;

use super::caches::{ImageCache, SkiaCaches, SkiaConfig};
use super::renderer::map_image_renderer_error;
use super::sinks::{SkCanvasSink, SkPictureRecorderSink};
use super::target::{supported_image_formats, wgpu_texture_format_for_image_buffer_format};
use super::text::SkiaFontCache;
use crate::Error;
use imaging::RgbaImage;
use imaging::record::Scene;
use imaging::render::{
    ImageBufferFormat, ImageBufferTarget, ImageRenderer, ImageRendererError, ImageTargetError,
    RenderContentError, RenderSource, RenderUnsupportedError,
};
use std::cell::RefCell;
use std::rc::Rc;

#[cfg(feature = "gpu")]
fn encode_source_to_picture<S: RenderSource + ?Sized>(
    source: &mut S,
    width: u32,
    height: u32,
    tolerance: f64,
    image_cache: Rc<RefCell<ImageCache>>,
    font_cache: SkiaFontCache,
) -> Result<sk::Picture, Error> {
    source.validate().map_err(Error::InvalidSource)?;
    let bounds = kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut sink = SkPictureRecorderSink::new_with_caches(bounds, Some(image_cache), font_cache);
    sink.set_tolerance(tolerance);
    source
        .paint_after_validation(&mut sink)
        .map_err(Error::InvalidSource)?;
    sink.finish_picture()
}

#[cfg(feature = "gpu")]
#[derive(Debug)]
pub(super) struct SkiaGpuRendererState {
    pub(super) backend: GaneshBackend,
    device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    tolerance: f64,
    caches: SkiaCaches,
}

#[cfg(feature = "gpu")]
/// GPU Skia renderer that shares an app-owned `wgpu` device and queue and renders into
/// caller-owned textures.
#[derive(Debug)]
pub struct SkiaRenderer {
    pub(super) state: SkiaGpuRendererState,
    scratch: Option<ScratchTexture>,
}

#[cfg(feature = "gpu")]
impl SkiaGpuRendererState {
    fn check_extent(&self, width: u32, height: u32) -> Result<(), Error> {
        imaging::render::validate_rgba8_size(width, height).map_err(Error::Target)?;
        if width.max(height) > self.device.limits().max_texture_dimension_2d {
            return Err(Error::Target(ImageTargetError::DimensionsTooLarge));
        }
        Ok(())
    }

    fn checked_texture_size(texture: &wgpu::Texture) -> Result<(u32, u32), Error> {
        if texture.dimension() != wgpu::TextureDimension::D2 {
            return Err(Error::InvalidGpuTextureTarget(
                "Skia GPU renderer only supports 2D textures",
            ));
        }
        if texture.sample_count() != 1 {
            return Err(Error::InvalidGpuTextureTarget(
                "Skia GPU renderer only supports single-sampled textures",
            ));
        }
        if texture.mip_level_count() != 1 {
            return Err(Error::InvalidGpuTextureTarget(
                "Skia GPU renderer only supports single-mip textures",
            ));
        }
        if texture.depth_or_array_layers() != 1 {
            return Err(Error::InvalidGpuTextureTarget(
                "Skia GPU renderer only supports single-layer textures",
            ));
        }
        Ok((texture.width(), texture.height()))
    }

    fn prepare_texture_for_skia(&mut self, texture: &wgpu::Texture) -> Result<(), Error> {
        let _ = Self::checked_texture_size(texture)?;
        self.backend.can_wrap_texture_format(texture.format())?;
        if !texture
            .usage()
            .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
        {
            return Err(Error::InvalidGpuTextureTarget(
                "Skia GPU renderer requires RENDER_ATTACHMENT texture usage",
            ));
        }
        initialize_texture_for_wgpu(&self.device, &self.queue, texture);
        Ok(())
    }

    fn new(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        config: SkiaConfig,
    ) -> Result<Self, Error> {
        config.cache_config.apply();
        config
            .caches
            .set_image_cache_total_bytes_limit(config.cache_config.image_cache_total_bytes_limit);
        let backend = GaneshBackend::from_wgpu(&adapter, &device, &queue)?;
        Ok(Self {
            backend,
            device,
            queue,
            tolerance: 0.1,
            caches: config.caches,
        })
    }

    fn render_picture_to_texture(
        &mut self,
        picture: &sk::Picture,
        texture: &wgpu::Texture,
    ) -> Result<(), Error> {
        self.prepare_texture_for_skia(texture)?;
        let mut surface = self.backend.wrap_texture(texture)?;
        surface.canvas().clear(sk::Color::TRANSPARENT);
        surface.canvas().draw_picture(picture, None, None);
        self.backend
            .flush_surface(&mut surface, sk::gpu::SyncCpu::No)
    }

    fn render_source_into_texture(
        &mut self,
        source: &mut dyn RenderSource,
        texture: &wgpu::Texture,
    ) -> Result<(), Error> {
        source.validate().map_err(Error::InvalidSource)?;
        self.prepare_texture_for_skia(texture)?;
        let mut surface = self.backend.wrap_texture(texture)?;
        surface.canvas().clear(sk::Color::TRANSPARENT);
        let mut sink = SkCanvasSink::new_with_caches(
            surface.canvas(),
            Some(self.caches.image_cache()),
            self.caches.font_cache(),
        );
        sink.set_tolerance(self.tolerance);
        source
            .paint_after_validation(&mut sink)
            .map_err(Error::InvalidSource)?;
        sink.finish()?;
        self.backend
            .flush_surface(&mut surface, sk::gpu::SyncCpu::No)
    }

    fn render_picture_to_texture_for_readback(
        &mut self,
        picture: &sk::Picture,
        texture: &wgpu::Texture,
    ) -> Result<(), Error> {
        self.prepare_texture_for_skia(texture)?;
        let mut surface = self.backend.wrap_texture(texture)?;
        surface.canvas().clear(sk::Color::TRANSPARENT);
        surface.canvas().draw_picture(picture, None, None);
        self.backend
            .flush_surface(&mut surface, sk::gpu::SyncCpu::Yes)
    }
}

#[cfg(feature = "gpu")]
impl SkiaRenderer {
    /// Create a GPU renderer bound to an existing `wgpu` adapter, device, and queue.
    ///
    /// The adapter is used to select the active Ganesh interop backend at runtime. This matters
    /// on platforms like Windows where `wgpu` may run over either D3D12 or Vulkan.
    pub fn new(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Result<Self, Error> {
        Self::new_with_config(adapter, device, queue, SkiaConfig::new())
    }

    /// Create a GPU renderer using the provided shared caches and cache budgets.
    pub fn new_with_config(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        config: SkiaConfig,
    ) -> Result<Self, Error> {
        Ok(Self {
            state: SkiaGpuRendererState::new(adapter, device, queue, config)?,
            scratch: None,
        })
    }

    /// Set the tolerance used when converting shapes to paths during scene encoding.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.state.tolerance = tolerance;
    }

    /// Drop any realized image resources cached by the renderer.
    pub fn clear_cached_images(&mut self) {
        self.state.caches.image_cache().borrow_mut().clear();
    }

    /// Drop all renderer-local caches, including shared font state.
    pub fn clear_caches(&mut self) {
        self.state.caches.clear();
    }

    /// Lower a semantic [`imaging::record::Scene`] into a native [`skia_safe::Picture`].
    pub fn encode_scene(
        &mut self,
        scene: &Scene,
        width: u32,
        height: u32,
    ) -> Result<sk::Picture, Error> {
        let mut source = scene;
        encode_source_to_picture(
            &mut source,
            width,
            height,
            self.state.tolerance,
            self.state.caches.image_cache(),
            self.state.caches.font_cache(),
        )
    }

    /// Render a native [`skia_safe::Picture`] into a caller-owned `wgpu::Texture`.
    ///
    /// The texture must come from the same `wgpu::Device` and backend used to create this
    /// renderer. It must be a 2D, single-sampled, single-layer, single-mip texture with
    /// `wgpu::TextureUsages::RENDER_ATTACHMENT`, and its format must be one of
    /// [`TextureRenderer::supported_texture_formats`].
    pub fn render_picture_to_texture(
        &mut self,
        picture: &sk::Picture,
        texture: &wgpu::Texture,
    ) -> Result<(), Error> {
        self.state.render_picture_to_texture(picture, texture)
    }
}

#[cfg(feature = "gpu")]
impl TextureRenderer for SkiaRenderer {
    type TextureTarget = wgpu::Texture;

    fn create(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Result<Self, TextureRendererError> {
        Self::new(adapter, device, queue).map_err(map_texture_renderer_error)
    }

    fn supported_texture_formats(&self) -> Vec<wgpu::TextureFormat> {
        self.state.backend.supported_texture_formats()
    }

    fn render_source_into_texture(
        &mut self,
        source: &mut dyn RenderSource,
        target: Self::TextureTarget,
    ) -> Result<(), TextureRendererError> {
        self.state
            .render_source_into_texture(source, &target)
            .map_err(map_texture_renderer_error)
    }

    fn render_source_texture(
        &mut self,
        source: &mut dyn RenderSource,
        width: u32,
        height: u32,
    ) -> Result<wgpu::Texture, TextureRendererError> {
        self.state
            .check_extent(width, height)
            .map_err(map_texture_renderer_error)?;
        let texture = ScratchTexture::new(
            &self.state.device,
            width,
            height,
            wgpu::TextureFormat::Rgba8Unorm,
            "imaging_skia gpu render target",
        )
        .texture()
        .clone();
        self.state
            .render_source_into_texture(source, &texture)
            .map_err(map_texture_renderer_error)?;
        Ok(texture)
    }
}

#[cfg(feature = "gpu")]
impl SkiaRenderer {
    fn scratch_texture(&mut self, width: u32, height: u32) -> wgpu::Texture {
        self.scratch_texture_for_format(width, height, wgpu::TextureFormat::Rgba8Unorm)
    }

    fn scratch_texture_for_format(
        &mut self,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> wgpu::Texture {
        if self
            .scratch
            .as_ref()
            .is_some_and(|scratch| scratch.format() != format)
        {
            self.scratch = None;
        }
        let scratch = self.scratch.get_or_insert_with(|| {
            ScratchTexture::new(
                &self.state.device,
                width,
                height,
                format,
                "imaging_skia gpu scratch target",
            )
        });
        scratch.resize(&self.state.device, width, height);
        scratch.texture().clone()
    }

    /// Render a native [`skia_safe::Picture`] into an RGBA8 image (unpremultiplied).
    pub fn render_picture_into(
        &mut self,
        picture: &sk::Picture,
        width: u32,
        height: u32,
        image: &mut RgbaImage,
    ) -> Result<(), Error> {
        self.state.check_extent(width, height)?;
        let scratch = self.scratch_texture(width, height);
        self.state
            .render_picture_to_texture_for_readback(picture, &scratch)?;
        read_texture_into(
            &self.state.device,
            &self.state.queue,
            &scratch,
            width,
            height,
            image,
        )
        .map_err(|err| match err {
            ReadbackError::DevicePoll => Error::Internal("wgpu device poll failed"),
            ReadbackError::CallbackDropped => Error::Internal("wgpu readback callback dropped"),
            ReadbackError::BufferMap => Error::Internal("wgpu readback buffer map failed"),
            ReadbackError::InvalidTargetStride => {
                Error::Internal("image target row stride is too small")
            }
            ReadbackError::InvalidTargetBuffer => {
                Error::Internal("image target buffer is too small")
            }
            ReadbackError::PixelConversion => Error::Internal("GPU image pixel conversion failed"),
        })
    }

    /// Render a native [`skia_safe::Picture`] and return an RGBA8 image (unpremultiplied).
    pub fn render_picture(
        &mut self,
        picture: &sk::Picture,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, Error> {
        let mut image = RgbaImage::new(0, 0);
        self.render_picture_into(picture, width, height, &mut image)?;
        Ok(image)
    }
}

#[cfg(feature = "gpu")]
impl ImageRenderer for SkiaRenderer {
    fn supported_image_formats(&self) -> Vec<ImageBufferFormat> {
        supported_image_formats()
    }

    fn render_source_into(
        &mut self,
        source: &mut dyn RenderSource,
        target: ImageBufferTarget<'_>,
    ) -> Result<(), ImageRendererError> {
        self.state
            .check_extent(target.width, target.height)
            .map_err(map_image_renderer_error)?;
        let texture_format = wgpu_texture_format_for_image_buffer_format(target.format)
            .map_err(map_image_renderer_error)?;
        let picture = encode_source_to_picture(
            source,
            target.width,
            target.height,
            self.state.tolerance,
            self.state.caches.image_cache(),
            self.state.caches.font_cache(),
        )
        .map_err(map_image_renderer_error)?;
        let texture = self.scratch_texture_for_format(target.width, target.height, texture_format);
        initialize_texture_for_wgpu(&self.state.device, &self.state.queue, &texture);
        let mut surface = self
            .state
            .backend
            .wrap_texture(&texture)
            .map_err(map_image_renderer_error)?;
        surface.canvas().clear(sk::Color::TRANSPARENT);
        surface.canvas().draw_picture(&picture, None, None);
        self.state
            .backend
            .flush_surface(&mut surface, sk::gpu::SyncCpu::Yes)
            .map_err(map_image_renderer_error)?;
        drop(surface);
        read_texture_into_target(
            &self.state.device,
            &self.state.queue,
            &texture,
            target.width,
            target.height,
            target.data,
            target.bytes_per_row,
        )
        .map_err(map_readback_image_error)
    }
}

#[cfg(feature = "gpu")]
fn map_readback_image_error(error: ReadbackError) -> ImageRendererError {
    use imaging::render::GpuReadbackError;
    match error {
        ReadbackError::DevicePoll => ImageRendererError::Readback(GpuReadbackError::DevicePoll),
        ReadbackError::CallbackDropped => {
            ImageRendererError::Readback(GpuReadbackError::CallbackDropped)
        }
        ReadbackError::BufferMap => ImageRendererError::Readback(GpuReadbackError::BufferMap),
        ReadbackError::InvalidTargetStride => ImageRendererError::Target(
            ImageTargetError::InvalidTarget("image target row stride is too small"),
        ),
        ReadbackError::InvalidTargetBuffer => {
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        }
        ReadbackError::PixelConversion => {
            ImageRendererError::backend(Error::Internal("GPU image pixel conversion failed"))
        }
    }
}

#[cfg(feature = "gpu")]
fn map_texture_renderer_error(error: Error) -> TextureRendererError {
    match error {
        Error::InvalidSource(error) => {
            TextureRendererError::Content(RenderContentError::InvalidSource(error))
        }
        Error::UnsupportedExternalImage => {
            TextureRendererError::Unsupported(RenderUnsupportedError::ExternalImage)
        }
        Error::UnsupportedBackdropFilter => {
            TextureRendererError::Unsupported(RenderUnsupportedError::BackdropFilter)
        }
        Error::UnsupportedFilter => {
            TextureRendererError::Unsupported(RenderUnsupportedError::Filter)
        }
        Error::UnsupportedGlyphTransform => {
            TextureRendererError::Unsupported(RenderUnsupportedError::Glyph)
        }
        Error::Target(ImageTargetError::InvalidTarget(message)) => {
            TextureRendererError::Target(TextureTargetError::InvalidTarget(message))
        }
        Error::Target(ImageTargetError::DimensionsTooLarge)
        | Error::Internal("render width too large" | "render height too large") => {
            TextureRendererError::Target(TextureTargetError::DimensionsTooLarge)
        }
        Error::UnsupportedGpuTextureFormat => {
            TextureRendererError::Target(TextureTargetError::UnsupportedTextureFormat)
        }
        Error::InvalidGpuTextureTarget(message) => {
            TextureRendererError::Target(TextureTargetError::InvalidTarget(message))
        }
        Error::UnsupportedGpuBackend => {
            TextureRendererError::Target(TextureTargetError::UnsupportedGpuBackend)
        }
        Error::CreateGpuContext(message) => {
            TextureRendererError::Target(TextureTargetError::CreateGpuContext(message))
        }
        Error::CreateGpuSurface => {
            TextureRendererError::Target(TextureTargetError::CreateGpuSurface)
        }
        other => TextureRendererError::backend(other),
    }
}

#[cfg(feature = "gpu")]
fn initialize_texture_for_wgpu(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
) {
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("imaging_skia texture init"),
    });
    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("imaging_skia texture init"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    drop(_pass);
    queue.submit([encoder.finish()]);
}
