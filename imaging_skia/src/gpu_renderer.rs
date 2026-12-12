// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use super::external_images::{self, ExternalTextures};
use super::ganesh::GaneshBackend;
use super::gpu_readback::{
    ReadbackError, ScratchTexture, read_texture_into, read_texture_into_target,
};
use imaging_wgpu::{
    TextureImageError, TextureImageRenderer, TextureRenderer, TextureRendererError,
    TextureTargetError,
};
use skia_safe as sk;

use super::caches::{ImageSources, SkiaCaches, SkiaConfig};
use super::renderer::map_image_renderer_error;
use super::sinks::{SkCanvasSink, SkPictureRecorderSink};
use super::target::{supported_image_formats, wgpu_texture_format_for_image_buffer_format};
use super::text::SkiaFontCache;
use crate::Error;
use imaging::record::Scene;
use imaging::render::{
    ImageBufferFormat, ImageBufferTarget, ImageRenderer, ImageRendererError, ImageTargetError,
    RenderContentError, RenderSource, RenderUnsupportedError,
};
use imaging::{ExternalImage, RgbaImage};
use std::collections::hash_map::Entry;
use std::rc::Rc;

#[cfg(feature = "gpu")]
fn encode_source_to_picture<S: RenderSource + ?Sized>(
    source: &mut S,
    width: u32,
    height: u32,
    tolerance: f64,
    images: ImageSources,
    font_cache: SkiaFontCache,
) -> Result<sk::Picture, Error> {
    source.validate().map_err(Error::InvalidSource)?;
    let bounds = kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut sink = SkPictureRecorderSink::new_with_sources(bounds, images, font_cache);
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
    external_textures: ExternalTextures,
}

#[cfg(feature = "gpu")]
/// GPU Skia renderer that shares an app-owned `wgpu` device and queue and renders into
/// caller-owned textures.
#[derive(Debug)]
pub struct SkiaRenderer {
    pub(super) state: SkiaGpuRendererState,
    scratch: Option<ScratchTexture>,
    identity: Rc<()>,
}

/// A retained GPU scene and its external image bindings, owned by the renderer that encoded it.
///
/// Each render samples the current contents of the retained textures. Unbinding a handle
/// affects future encodings, and leaves existing scenes' bindings intact.
#[derive(Debug)]
pub struct SkiaEncodedScene {
    scene: Scene,
    textures: ExternalTextures,
    renderer: Rc<()>,
}

#[cfg(feature = "gpu")]
impl SkiaGpuRendererState {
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
            external_textures: ExternalTextures::new(),
        })
    }

    fn picture_image_sources(&self) -> ImageSources {
        ImageSources {
            raster: Some(self.caches.image_cache()),
            external: None,
        }
    }

    fn image_sources(&mut self, textures: &ExternalTextures) -> Result<ImageSources, Error> {
        let mut images = self.picture_image_sources();
        if external_images::SUPPORTED {
            images.external = Some(Rc::new(external_images::snapshot_images(
                &self.device,
                &self.queue,
                &mut self.backend,
                textures,
            )?));
        }
        Ok(images)
    }

    fn render_picture_to_texture(
        &mut self,
        picture: &sk::Picture,
        texture: &wgpu::Texture,
        sync: sk::gpu::SyncCpu,
    ) -> Result<(), Error> {
        self.prepare_texture_for_skia(texture)?;
        let mut surface = self.backend.wrap_texture(texture)?;
        surface.canvas().clear(sk::Color::TRANSPARENT);
        surface.canvas().draw_picture(picture, None, None);
        self.backend.flush_surface(&mut surface, sync)
    }

    fn render_source_into_texture(
        &mut self,
        source: &mut dyn RenderSource,
        texture: &wgpu::Texture,
        sync: sk::gpu::SyncCpu,
    ) -> Result<(), Error> {
        source.validate().map_err(Error::InvalidSource)?;
        if self.external_textures.is_empty() {
            let images = self.image_sources(&ExternalTextures::new())?;
            return self.render_validated_source(source, texture, images, sync);
        }

        // An immediate source emits commands once. Collect the referenced images before
        // touching the target so all source copies precede Skia's drawing commands.
        let mut scene = Scene::new();
        source
            .paint_after_validation(&mut scene)
            .map_err(Error::InvalidSource)?;
        let bindings = external_images::scene_bindings(&scene, &self.external_textures)?;
        let images = self.image_sources(&bindings)?;
        self.render_validated_source(&mut scene, texture, images, sync)
    }

    fn render_validated_source(
        &mut self,
        source: &mut dyn RenderSource,
        texture: &wgpu::Texture,
        images: ImageSources,
        sync: sk::gpu::SyncCpu,
    ) -> Result<(), Error> {
        self.prepare_texture_for_skia(texture)?;
        let mut surface = self.backend.wrap_texture(texture)?;
        surface.canvas().clear(sk::Color::TRANSPARENT);
        let mut sink = SkCanvasSink::new_with_sources(
            surface.canvas(),
            images,
            Some(self.caches.font_cache()),
        );
        sink.set_tolerance(self.tolerance);
        source
            .paint_after_validation(&mut sink)
            .map_err(Error::InvalidSource)?;
        sink.finish()?;
        self.backend.flush_surface(&mut surface, sync)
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
            identity: Rc::new(()),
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
    ///
    /// Use [`Self::encode_scene_with_external_images`] for a scene that uses external images.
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
            self.state.picture_image_sources(),
            self.state.caches.font_cache(),
        )
    }

    /// Retain a scene and the current bindings of all its external images.
    ///
    /// Returns [`Error::UnboundImage`] if a referenced image has no binding.
    /// Replay the result with [`Self::render_encoded_scene_to_texture`].
    pub fn encode_scene_with_external_images(
        &self,
        scene: &Scene,
    ) -> Result<SkiaEncodedScene, Error> {
        scene.validate().map_err(Error::InvalidSource)?;
        let textures = external_images::scene_bindings(scene, &self.state.external_textures)?;
        Ok(SkiaEncodedScene {
            scene: scene.clone(),
            textures,
            renderer: self.identity.clone(),
        })
    }

    /// Render a retained scene into a caller-owned texture.
    ///
    /// The target must meet the requirements of [`Self::render_picture_to_texture`].
    /// Submit texture writes on the renderer's queue before calling this method.
    pub fn render_encoded_scene_to_texture(
        &mut self,
        scene: &SkiaEncodedScene,
        texture: &wgpu::Texture,
    ) -> Result<(), Error> {
        if !Rc::ptr_eq(&scene.renderer, &self.identity) {
            return Err(Error::WrongRenderer);
        }
        let images = self.state.image_sources(&scene.textures)?;
        let mut source = &scene.scene;
        self.state
            .render_validated_source(&mut source, texture, images, sk::gpu::SyncCpu::No)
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
        self.state
            .render_picture_to_texture(picture, texture, sk::gpu::SyncCpu::No)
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
            .render_source_into_texture(source, &target, sk::gpu::SyncCpu::No)
            .map_err(map_texture_renderer_error)
    }

    fn render_source_texture(
        &mut self,
        source: &mut dyn RenderSource,
        width: u32,
        height: u32,
    ) -> Result<wgpu::Texture, TextureRendererError> {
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
            .render_source_into_texture(source, &texture, sk::gpu::SyncCpu::No)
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
        let scratch = self.scratch_texture(width, height);
        self.state
            .render_picture_to_texture(picture, &scratch, sk::gpu::SyncCpu::Yes)?;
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
        let mut image = RgbaImage::new(width, height);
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
        let texture_format = wgpu_texture_format_for_image_buffer_format(target.format)
            .map_err(map_image_renderer_error)?;
        let texture = if self.state.external_textures.is_empty() {
            let images = self
                .state
                .image_sources(&ExternalTextures::new())
                .map_err(map_image_renderer_error)?;
            let picture = encode_source_to_picture(
                source,
                target.width,
                target.height,
                self.state.tolerance,
                images,
                self.state.caches.font_cache(),
            )
            .map_err(map_image_renderer_error)?;
            let texture =
                self.scratch_texture_for_format(target.width, target.height, texture_format);
            self.state
                .render_picture_to_texture(&picture, &texture, sk::gpu::SyncCpu::Yes)
                .map_err(map_image_renderer_error)?;
            texture
        } else {
            let texture =
                self.scratch_texture_for_format(target.width, target.height, texture_format);
            self.state
                .render_source_into_texture(source, &texture, sk::gpu::SyncCpu::Yes)
                .map_err(map_image_renderer_error)?;
            texture
        };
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

/// Metal accepts single-sampled, single-layer `Rgba8Unorm` and `Bgra8Unorm` textures
/// from the renderer's device, with `COPY_SRC` usage and premultiplied alpha.
/// Skia takes a GPU copy of each referenced texture's base mip per render.
impl TextureImageRenderer for SkiaRenderer {
    fn bind_image(
        &mut self,
        image: &ExternalImage,
        texture: &wgpu::Texture,
    ) -> Result<(), TextureImageError> {
        external_images::validate_binding(image, texture)?;
        match self.state.external_textures.entry(image.clone()) {
            Entry::Vacant(entry) => {
                entry.insert(texture.clone());
                Ok(())
            }
            Entry::Occupied(_) => Err(TextureImageError::AlreadyBound),
        }
    }

    fn unbind_image(&mut self, image: &ExternalImage) -> bool {
        self.state.external_textures.remove(image).is_some()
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
        Error::UnboundImage(image) => {
            TextureRendererError::Content(RenderContentError::UnboundImage(image))
        }
        Error::UnsupportedFilter => {
            TextureRendererError::Unsupported(RenderUnsupportedError::Filter)
        }
        Error::UnsupportedGlyphTransform => {
            TextureRendererError::Unsupported(RenderUnsupportedError::Glyph)
        }
        Error::Internal("render width too large" | "render height too large") => {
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
