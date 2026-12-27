// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Vello GPU backend for `imaging`.
//!
//! This crate provides a headless CPU/GPU renderer that consumes native
//! [`VelloGpuScene`] values and renders them to GPU targets or RGBA8 image data using
//! `vello_gpu` + `wgpu`.
//!
//! Semantic [`imaging::record::Scene`] values can be lowered to native Vello GPU scenes through
//! [`VelloGpuRenderer::encode_scene`].
//!
//! In UI integrations, the host application should usually own the `wgpu` device, queue, and
//! presentation targets, then pass those handles into [`VelloGpuRenderer`].
//!
//! Recorded scenes with inline image brushes are uploaded through a renderer-scoped image registry
//! and bound as sampled textures. Encoded scenes retain these uploads
//! until reset or dropped. Use [`VelloGpuSceneSink::with_renderer`]
//! when recording directly into a native [`VelloGpuScene`] and you want the same image
//! support.
//!
//! Alpha masks render the mask scene into an isolated `DestIn` layer, preserving its paint,
//! blending, and image bindings. Luminance masks first composite the mask on the GPU,
//! then convert its pixels to coverage in sRGB or linear sRGB. Each render uses one
//! shared color surface and one RGBA8 coverage texture per luminance mask at scene size.
//!
//! Filter chains and sequential graphs use nested single-primitive layers. Graph
//! crops apply before sampling and between effects. Branching graphs and
//! linear-light blurs return [`Error::UnsupportedFilter`]. Gaussian blurs support independent
//! X/Y standard deviations in destination coordinates. Drop shadows require equal
//! deviations. Filters that require a non-axis-aligned blur kernel return
//! [`Error::UnsupportedFilter`].
//! Blurred rounded rectangles use the renderer's native analytic draw.
//!
//! Synthetic emboldening expands the outline by the requested amount in font-size
//! pixels before the glyph and run transforms are applied.
//!
//! # Render targets
//!
//! When rendering into a caller-provided texture view, pass the full texture width and
//! height and use a view of mip level zero. A size mismatch returns
//! [`Error::InvalidTargetDimensions`]. [`VelloGpuRenderer`] supplies the texture bindings
//! for encoded images when rendering a [`VelloGpuScene`].
//!
//! # Select a `wgpu` backend
//!
//! Applications choose which graphics backends to compile through their own `wgpu` dependency.
//! This `Cargo.toml` entry selects Metal on macOS.
//!
//! ```toml
//! [dependencies]
//! wgpu = { version = "30.0.2", default-features = false, features = ["metal"] }
//! ```
//!
//! To use the default backends, add `wgpu = "30.0.2"` instead.
//!
//! # Render a recorded scene
//!
//! Record commands into [`imaging::record::Scene`], then render them with
//! [`VelloGpuRenderer`].
//!
//! ```no_run
//! use imaging::{Painter, record};
//! use imaging_vello_gpu::VelloGpuRenderer;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let paint = Brush::Solid(Color::from_rgb8(0x2a, 0x6f, 0xdb));
//!     let mut scene = record::Scene::new();
//!
//!     {
//!         let mut painter = Painter::new(&mut scene);
//!         painter.fill_rect(Rect::new(0.0, 0.0, 128.0, 128.0), &paint);
//!     }
//!
//!     # let device: imaging_vello_gpu::wgpu::Device = todo!();
//!     # let queue: imaging_vello_gpu::wgpu::Queue = todo!();
//!     let mut renderer = VelloGpuRenderer::new(device, queue);
//!     let native = renderer.encode_scene(&scene, 128, 128)?;
//!     let image = renderer.render(&native, 128, 128)?;
//!     assert_eq!(image.width, 128);
//!     Ok(())
//! }
//! ```
//!
//! # Record a Vello GPU scene
//!
//! If you want a backend-native retained scene without owning a full renderer, wrap an existing
//! [`VelloGpuScene`] with [`VelloGpuSceneSink`].
//!
//! ```no_run
//! use imaging::Painter;
//! use imaging_vello_gpu::{VelloGpuScene, VelloGpuSceneSink};
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_vello_gpu::Error> {
//!     let paint = Brush::Solid(Color::from_rgb8(0x1d, 0x4e, 0x89));
//!     let mut scene = VelloGpuScene::new(128, 128)?;
//!     scene.reset();
//!
//!     {
//!         let mut sink = VelloGpuSceneSink::new(&mut scene);
//!         let mut painter = Painter::new(&mut sink);
//!         painter.fill_rect(Rect::new(0.0, 0.0, 128.0, 128.0), &paint);
//!         sink.finish()?;
//!     }
//!
//!     Ok(())
//! }
//! ```
//!
//! Use [`VelloGpuSceneSink::with_renderer`] instead when the scene uses image brushes or
//! bitmap glyphs, such as color emoji from `sbix` or `CBDT` fonts.
//!
//! # Record image brushes
//!
//! Use [`VelloGpuSceneSink::with_renderer`] when recording image brushes directly into a
//! native [`VelloGpuScene`]. The sink uploads images through the renderer and reuses them
//! across later recordings and renders.
//!
//! ```no_run
//! use std::sync::Arc;
//!
//! use imaging::Painter;
//! use imaging_vello_gpu::{VelloGpuRenderer, VelloGpuScene, VelloGpuSceneSink};
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Blob, Brush, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
//!
//! fn main() -> Result<(), imaging_vello_gpu::Error> {
//!     let image = ImageData {
//!         data: Blob::new(Arc::new([
//!             0xff, 0x20, 0x20, 0xff, 0x20, 0xff, 0x20, 0xff, 0x20, 0x20, 0xff, 0xff, 0xff,
//!             0xff, 0x20, 0xff,
//!         ])),
//!         format: ImageFormat::Rgba8,
//!         alpha_type: ImageAlphaType::Alpha,
//!         width: 2,
//!         height: 2,
//!     };
//!     let brush = Brush::Image(ImageBrush::new(image));
//!
//!     # let device: imaging_vello_gpu::wgpu::Device = todo!();
//!     # let queue: imaging_vello_gpu::wgpu::Queue = todo!();
//!     let mut renderer = VelloGpuRenderer::new(device, queue);
//!     let mut scene = VelloGpuScene::new(128, 128)?;
//!     scene.reset();
//!
//!     {
//!         let mut sink = VelloGpuSceneSink::with_renderer(&mut scene, &mut renderer);
//!         let mut painter = Painter::new(&mut sink);
//!         painter.fill_rect(Rect::new(0.0, 0.0, 128.0, 128.0), &brush);
//!         sink.finish()?;
//!     }
//!
//!     let image = renderer.render(&scene, 128, 128)?;
//!     assert_eq!(image.width, 128);
//!     Ok(())
//! }
//! ```
//!
//! # Render an encoded Vello GPU scene
//!
//! If you already have a [`VelloGpuScene`], pass it directly to [`VelloGpuRenderer`].
//!
//! ```no_run
//! use imaging::Painter;
//! use imaging_vello_gpu::{VelloGpuRenderer, VelloGpuScene, VelloGpuSceneSink};
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_vello_gpu::Error> {
//!     let paint = Brush::Solid(Color::from_rgb8(0xd9, 0x77, 0x06));
//!     let mut scene = VelloGpuScene::new(128, 128)?;
//!     scene.reset();
//!
//!     {
//!         let mut sink = VelloGpuSceneSink::new(&mut scene);
//!         let mut painter = Painter::new(&mut sink);
//!         painter.fill_rect(Rect::new(16.0, 16.0, 112.0, 112.0), &paint);
//!         sink.finish()?;
//!     }
//!
//!     # let device: imaging_vello_gpu::wgpu::Device = todo!();
//!     # let queue: imaging_vello_gpu::wgpu::Queue = todo!();
//!     let mut renderer = VelloGpuRenderer::new(device, queue);
//!     let image = renderer.render(&scene, 128, 128)?;
//!     assert_eq!(image.width, 128);
//!     Ok(())
//! }
//! ```

//! # External images
//!
//! Bind a caller-owned texture to an [`imaging::ExternalImage`], then use it through the
//! normal image brush or drawing API. Encoded scenes retain their bindings after unbinding.
//! The texture must come from the renderer's device; see the `TextureImageRenderer`
//! implementation below for format, usage, and alpha requirements.
//!
//! ```no_run
//! use imaging::{ExternalImage, Painter, record};
//! use imaging_wgpu::TextureImageRenderer;
//! use imaging::peniko::ImageAlphaType;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let mut renderer: imaging_vello_gpu::VelloGpuRenderer = todo!();
//! # let texture: imaging_vello_gpu::wgpu::Texture = todo!();
//! let image = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
//! renderer.bind_image(&image, &texture)?;
//! let mut scene = record::Scene::new();
//! Painter::new(&mut scene).draw_image(&image, imaging::kurbo::Affine::IDENTITY);
//! let encoded = renderer.encode_scene(&scene, 2, 2)?;
//! renderer.unbind_image(&image);
//! let output = renderer.render(&encoded, 2, 2)?;
//! # Ok(())
//! # }
//! ```

#![deny(unsafe_code)]
#![cfg_attr(not(test), warn(unused_crate_dependencies))]

mod image_registry;
mod luminance;
mod scene;
mod scene_sink;
mod wgpu_support;

use image_registry::{ImageRegistry, ImageTexture, ImageTextureBinding};
use imaging::RgbaImage;
use imaging::record::{ContextNote, Scene, ValidateError};
use imaging::render::{
    GpuReadbackError, ImageBufferFormat, ImageBufferTarget, ImageRenderer, ImageRendererError,
    ImageTargetError, RenderContentError, RenderSource, RenderUnsupportedError, SceneRenderError,
};
pub use imaging_wgpu::wgpu;
use imaging_wgpu::{TextureRenderer, TextureViewTarget};
use imaging_wgpu::{TextureRendererError, TextureTargetError};
use std::sync::Arc;
pub use vello_gpu;
use vello_gpu::{
    Level, MemorySettings, RenderError, RenderOptions, RenderSettings, RenderTarget,
    RenderTargetConfig, SizeU16, TextureBindings,
};
use wgpu::{CommandEncoderDescriptor, TextureFormat};

use crate::wgpu_support::{
    OffscreenTarget, ReadbackError, create_texture, read_texture_into, read_texture_into_target,
    unpremultiply_rgba8_in_place, unpremultiply_rgba8_target,
};

pub use scene::VelloGpuScene;
pub use scene_sink::VelloGpuSceneSink;

/// Errors that can occur when rendering via Vello GPU.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The requested render dimensions are incompatible with the target.
    Target(TextureTargetError),
    /// The encoded scene belongs to a different renderer.
    WrongRenderer,
    /// An external image has no binding on this renderer.
    UnboundImage(imaging::ExternalImage),
    /// The source failed shared paint validation.
    InvalidSource(ValidateError),
    /// The requested dimensions differ from the render target texture's dimensions.
    InvalidTargetDimensions,
    /// A color or depth attachment is incompatible with the Vello GPU renderer.
    InvalidAttachment(&'static str),
    /// An inline image brush could not be uploaded or requires a renderer-backed sink.
    UnsupportedImageBrush,
    /// Destructive glyph blending is not supported by Vello GPU.
    UnsupportedGlyphBlend,
    /// A bitmap glyph image, such as a color emoji, could not be uploaded or requires a
    /// renderer-backed sink.
    UnsupportedBitmapGlyph,
    /// A filter configuration could not be translated.
    UnsupportedFilter,
    /// The tile exceeded the raster budget or its contents could not be rendered.
    Pattern(ImageRendererError),
    /// The requested backdrop filters cannot be rendered.
    UnsupportedBackdropFilter,
    /// The mask surface cannot be represented on this device.
    UnsupportedMask,
    /// Blurred rounded rectangle parameters cannot be represented by the native renderer.
    UnsupportedBlurredRoundedRect,
    /// Vello GPU returned a render error.
    Render(RenderError),
    /// An internal invariant was violated.
    Internal(&'static str),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::WrongRenderer => f.write_str("encoded scene belongs to a different renderer"),
            Self::UnboundImage(image) => write!(
                f,
                "external image ({} × {}) has no renderer binding",
                image.width(),
                image.height()
            ),
            Self::InvalidSource(err) => core::fmt::Display::fmt(err, f),
            Self::InvalidTargetDimensions => {
                f.write_str("render dimensions must match the target texture")
            }
            Self::InvalidAttachment(reason) => f.write_str(reason),
            Self::UnsupportedImageBrush => f.write_str(
                "Vello GPU could not upload the image brush or requires a renderer-backed sink",
            ),
            Self::UnsupportedGlyphBlend => {
                f.write_str("Vello GPU does not support destructive glyph blending")
            }
            Self::UnsupportedBitmapGlyph => f.write_str(
                "Vello GPU could not upload the bitmap glyph or requires a renderer-backed sink",
            ),
            Self::Pattern(err) => write!(f, "cannot render pattern tile: {err}"),
            Self::UnsupportedFilter => core::fmt::Display::fmt(&RenderUnsupportedError::Filter, f),
            Self::UnsupportedBackdropFilter => {
                core::fmt::Display::fmt(&RenderUnsupportedError::BackdropFilter, f)
            }
            Self::UnsupportedMask => {
                f.write_str("mask dimensions exceed the supported texture size")
            }
            Self::UnsupportedBlurredRoundedRect => {
                f.write_str("Vello GPU cannot represent these blurred rounded rectangle parameters")
            }
            Self::Render(err) => write!(f, "Vello GPU rendering failed: {err}"),
            Self::Target(error) => core::fmt::Display::fmt(error, f),
            Self::Internal(message) => write!(f, "Vello GPU renderer error: {message}"),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::InvalidSource(error) => Some(error),
            Self::Target(error) => Some(error),
            Self::Pattern(error) => Some(error),
            Self::Render(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub(crate) struct VelloGpuRendererState {
    identity: Arc<()>,
    renderer: vello_gpu::Renderer,
    level: Level,
    resources: vello_gpu::Resources,
    device: wgpu::Device,
    queue: wgpu::Queue,
    tolerance: f64,
    image_registry: ImageRegistry,
    luminance: luminance::LuminancePass,
    external_images: std::collections::HashMap<imaging::ExternalImage, Arc<ImageTexture>>,
}

/// Target-oriented renderer that executes `imaging` commands using `vello_gpu` + `wgpu`.
///
/// This type owns backend state and uploaded images, but it does not own an offscreen render
/// target. Use it when the host application owns the destination texture view.
#[derive(Debug)]
pub struct VelloGpuRenderer {
    state: VelloGpuRendererState,
    target: Option<OffscreenTarget>,
}
/// [`VelloGpuRenderer`] implements [`TextureRenderer`] with [`TextureViewTarget`].
impl VelloGpuRendererState {
    fn check_target_size(&self, width: u32, height: u32) -> Result<(), Error> {
        let limit = self
            .device
            .limits()
            .max_texture_dimension_2d
            .min(u32::from(u16::MAX));
        if width.min(height) == 0 {
            return Err(Error::Target(TextureTargetError::InvalidTarget(
                "texture dimensions must be nonzero",
            )));
        }
        if width.max(height) > limit {
            return Err(Error::Target(TextureTargetError::DimensionsTooLarge));
        }
        Ok(())
    }

    fn new(device: wgpu::Device, queue: wgpu::Queue, settings: RenderSettings) -> Self {
        let level = settings.level();
        let (renderer, resources) = vello_gpu::Renderer::new_with(
            &device,
            &queue,
            &RenderTargetConfig {
                format: TextureFormat::Rgba8Unorm,
                width: 1,
                height: 1,
            },
            settings,
        );

        Self {
            identity: Arc::new(()),
            renderer,
            level,
            resources,
            device,
            queue,
            tolerance: 0.1,
            image_registry: ImageRegistry::default(),
            luminance: luminance::LuminancePass::default(),
            external_images: std::collections::HashMap::new(),
        }
    }
}

impl VelloGpuRenderer {
    /// Create a renderer using [`Self::default_memory_settings`] and Vello's other defaults.
    #[must_use]
    pub fn new(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let settings =
            RenderSettings::default().with_memory_settings(Self::default_memory_settings());
        Self::new_with_settings(device, queue, settings)
    }

    /// Return the memory settings used by [`Self::new`].
    ///
    /// Intermediate textures grow on demand up to the device's 2D texture limit.
    /// Start here to tune the glyph atlas or layer budget while retaining the other defaults.
    #[must_use]
    pub fn default_memory_settings() -> MemorySettings {
        let mut memory = MemorySettings::default();
        // Vello clamps the ceiling to the device limit during initialization.
        memory.layers_config.max_texture_size = SizeU16::new(u16::MAX);
        memory
    }

    /// Create a renderer with caller-supplied Vello settings.
    ///
    /// Vello applies the supplied memory policy and pipeline cache. Scenes encoded by this
    /// renderer also use the selected SIMD level. To build on Imaging's layer limits, pass
    /// [`Self::default_memory_settings`] to [`RenderSettings::with_memory_settings`].
    ///
    /// ```
    /// use imaging_vello_gpu::{VelloGpuRenderer, vello_gpu::RenderSettings, wgpu};
    ///
    /// # fn renderer(device: wgpu::Device, queue: wgpu::Queue) -> VelloGpuRenderer {
    /// let mut memory = VelloGpuRenderer::default_memory_settings();
    /// memory.layers_config.max_textures = Some(8);
    /// let settings = RenderSettings::default().with_memory_settings(memory);
    /// VelloGpuRenderer::new_with_settings(device, queue, settings)
    /// # }
    /// ```
    #[must_use]
    pub fn new_with_settings(
        device: wgpu::Device,
        queue: wgpu::Queue,
        settings: RenderSettings,
    ) -> Self {
        Self {
            state: VelloGpuRendererState::new(device, queue, settings),
            target: None,
        }
    }

    /// Bind an application-owned WebGPU external texture, such as a multi-planar video frame.
    ///
    /// Create the texture on this renderer's device with `wgpu::Features::EXTERNAL_TEXTURE`
    /// enabled. The image handle's dimensions must match the external texture descriptor.
    /// Use premultiplied alpha for RGBA input. YCbCr input is converted by wgpu and is opaque.
    ///
    /// Sampling uses the full texture with pad extension and nearest or bilinear filtering.
    /// Use a brush transform and drawing geometry to place or crop the frame.
    ///
    /// An encoded scene retains the frame it resolved during encoding. Unbind and bind a
    /// replacement before encoding a new frame. Keep frames and their planes valid until
    /// all submitted work that samples them has completed.
    pub fn bind_wgpu_external_texture(
        &mut self,
        image: &imaging::ExternalImage,
        texture: &wgpu::ExternalTexture,
    ) -> Result<(), imaging_wgpu::TextureImageError> {
        use imaging_wgpu::TextureImageError;
        if !self
            .state
            .device
            .features()
            .contains(wgpu::Features::EXTERNAL_TEXTURE)
        {
            return Err(TextureImageError::InvalidTexture(
                "Vello GPU external video requires EXTERNAL_TEXTURE on the renderer device",
            ));
        }
        let (width, height) = (image.width(), image.height());
        let limit = u32::from(u16::MAX).min(self.state.device.limits().max_texture_dimension_2d);
        if width == 0 || height == 0 || width > limit || height > limit {
            return Err(TextureImageError::InvalidTexture(
                "external video image dimensions are outside the supported range",
            ));
        }
        if image.alpha_type() != peniko::ImageAlphaType::AlphaPremultiplied {
            return Err(TextureImageError::UnsupportedAlphaType);
        }
        if self.state.external_images.contains_key(image) {
            return Err(TextureImageError::AlreadyBound);
        }
        self.state.external_images.insert(
            image.clone(),
            Arc::new(ImageTexture {
                id: self.state.image_registry.allocate_id(),
                binding: ImageTextureBinding::External {
                    texture: texture.clone(),
                    width,
                    height,
                },
                may_have_transparency: true,
            }),
        );
        Ok(())
    }

    /// Set the tolerance used when converting shapes to paths.
    pub fn set_tolerance(&mut self, tolerance: f64) {
        self.state.tolerance = tolerance;
    }

    /// Release unused uploaded images from the cache.
    ///
    /// Images referenced by encoded scenes stay alive until those scenes are reset or dropped.
    /// Call this again afterwards to release their cached allocations immediately.
    pub fn clear_cached_images(&mut self) {
        self.state.image_registry.clear();
    }

    /// Lower a semantic [`imaging::record::Scene`] into a native [`VelloGpuScene`].
    ///
    /// Encoding failures include authored scopes. Deferred masks inherit the scopes where
    /// the group began. Validation carries its own context in [`Error::InvalidSource`].
    /// GPU execution occurs when the encoded scene is rendered.
    pub fn encode_scene(
        &mut self,
        mut scene: &Scene,
        width: u32,
        height: u32,
    ) -> Result<VelloGpuScene, SceneRenderError<Error>> {
        let mut contexts = Vec::new();
        self.encode_source(&mut scene, width, height, Some(&mut contexts))
            .map_err(|error| SceneRenderError { error, contexts })
    }

    fn encode_source<S: RenderSource + ?Sized>(
        &mut self,
        source: &mut S,
        width: u32,
        height: u32,
        error_contexts: Option<&mut Vec<ContextNote>>,
    ) -> Result<VelloGpuScene, Error> {
        source.validate().map_err(Error::InvalidSource)?;
        let mut native = VelloGpuScene::new_with_level(width, height, self.state.level)?;
        let tolerance = self.state.tolerance;
        {
            let mut sink = VelloGpuSceneSink::with_renderer(&mut native, self);
            sink.set_tolerance(tolerance);
            if error_contexts.is_some() {
                sink.enable_context_trace();
            }
            source
                .paint_after_validation(&mut sink)
                .map_err(Error::InvalidSource)?;
            sink.finish_impl(error_contexts)?;
        }
        Ok(native)
    }

    /// Render a native [`VelloGpuScene`] into a caller-provided texture view.
    ///
    /// Use a view of mip level zero and pass the dimensions of the underlying texture.
    pub fn render_to_texture_view(
        &mut self,
        scene: &VelloGpuScene,
        texture_view: &wgpu::TextureView,
        width: u32,
        height: u32,
    ) -> Result<(), Error> {
        let mut encoder = self
            .state
            .device
            .create_command_encoder(&CommandEncoderDescriptor {
                label: Some("imaging_vello_gpu render"),
            });
        self.encode_to_texture_view(scene, texture_view, width, height, &mut encoder)?;
        self.state.queue.submit([encoder.finish()]);
        Ok(())
    }

    /// Encode a native scene into a caller-owned command encoder.
    ///
    /// This clears the entire target to transparent and draws at its origin.
    /// Use [`Self::encode_to_target`] to preserve pixels, offset the scene or supply depth.
    ///
    /// The encoder and target must belong to this renderer's device. Submit the
    /// finished encoder on this renderer's queue to execute the rendering. This
    /// method does not finish or submit the encoder; it may enqueue resource
    /// uploads on the queue. The target must support `RENDER_ATTACHMENT` usage.
    /// Use a view of mip level zero and pass the dimensions of the underlying texture.
    /// Submit this encoder before rendering again or resetting this renderer,
    /// because later work may reuse its intermediate resources.
    ///
    /// Use this to bracket rendering with timestamp queries, combine rendering
    /// and a final blit in one submission, or control submission boundaries.
    /// On error, discard the encoder: it may contain partially encoded work.
    pub fn encode_to_texture_view(
        &mut self,
        scene: &VelloGpuScene,
        texture_view: &wgpu::TextureView,
        width: u32,
        height: u32,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), Error> {
        let texture = texture_view.texture();
        if width != texture.width() || height != texture.height() {
            return Err(Error::InvalidTargetDimensions);
        }
        self.encode_to_target(
            scene,
            RenderTarget {
                view: texture_view,
                depth_view: None,
            },
            RenderOptions::default(),
            encoder,
        )
    }

    /// Encode a scene with Vello GPU's target initialization, offset and optional depth buffer.
    ///
    /// The color view must be a single-sample `Rgba8Unorm` attachment at mip level zero.
    /// The optional depth view must be a matching single-sample `Depth24Plus` attachment.
    /// Vello uses depth as scratch space. Both views and the encoder must belong to
    /// this renderer's device. Submit on its queue before rendering again. On error,
    /// discard the encoder, which may contain partially encoded work.
    ///
    /// [`vello_gpu::TargetInit::SrcOver`] composites over the existing color attachment.
    /// Clear rectangles use target coordinates, independent of the scene offset.
    /// They only control initialization. Draws can still affect pixels outside the rectangles.
    /// The options apply to the final target, leaving mask coordinates local to the scene.
    ///
    /// Vello GPU 0.5 can draw paths and filters past a scene's right or bottom
    /// edge when it falls inside the target between four-pixel tile boundaries
    /// ([Vello #2153](https://github.com/linebender/vello/pull/2153)).
    /// For strict isolation, render to a scene-sized texture before compositing.
    ///
    /// ```no_run
    /// use imaging_vello_gpu::{VelloGpuRenderer, VelloGpuScene, vello_gpu, wgpu};
    /// # fn overlay(renderer: &mut VelloGpuRenderer, scene: &VelloGpuScene,
    /// #     view: &wgpu::TextureView, encoder: &mut wgpu::CommandEncoder)
    /// #     -> Result<(), imaging_vello_gpu::Error> {
    /// let target = vello_gpu::RenderTarget { view, depth_view: None };
    /// let mut options = vello_gpu::RenderOptions::default();
    /// options.target_init = vello_gpu::TargetInit::SrcOver;
    /// options.offset = (24, 16);
    /// renderer.encode_to_target(scene, target, options, encoder)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn encode_to_target(
        &mut self,
        scene: &VelloGpuScene,
        target: RenderTarget<'_>,
        options: RenderOptions<'_>,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Result<(), Error> {
        if let Some(identity) = &scene.renderer
            && !Arc::ptr_eq(identity, &self.state.identity)
        {
            return Err(Error::WrongRenderer);
        }
        let color = target.view.texture();
        self.state
            .check_target_size(color.width(), color.height())?;
        // wgpu exposes the backing format, not the view's. An sRGB texture
        // can legitimately have an Rgba8Unorm view.
        if color.sample_count() != 1
            || !color
                .usage()
                .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
            || color.format().remove_srgb_suffix() != TextureFormat::Rgba8Unorm
        {
            return Err(Error::InvalidAttachment(
                "Vello GPU requires a single-sample Rgba8Unorm color attachment",
            ));
        }
        if let Some(depth) = target.depth_view {
            let depth = depth.texture();
            if depth.format() != TextureFormat::Depth24Plus
                || depth.sample_count() != 1
                || !depth
                    .usage()
                    .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
                || depth.width() != color.width()
                || depth.height() != color.height()
            {
                return Err(Error::InvalidAttachment(
                    "Vello GPU requires a single-sample Depth24Plus attachment matching the color target size",
                ));
            }
        }
        let mut bindings = TextureBindings::new();
        for (&id, image) in &scene.images {
            match &image.binding {
                ImageTextureBinding::View(view) => bindings.insert(id, view.clone()),
                ImageTextureBinding::External {
                    texture,
                    width,
                    height,
                } => bindings.insert_wgpu_external_texture(id, texture.clone(), *width, *height),
            }
        }
        if !scene.masks.is_empty() {
            self.state.encode_masks(scene, encoder, &mut bindings)?;
        }
        self.state
            .renderer
            .render(
                &scene.native,
                &mut self.state.resources,
                encoder,
                target,
                &bindings,
                options,
            )
            .map_err(Error::Render)
    }

    fn ensure_target(&mut self, width: u32, height: u32) -> &OffscreenTarget {
        let target = self
            .target
            .get_or_insert_with(|| OffscreenTarget::new(&self.state.device, width, height));
        target.resize(&self.state.device, width, height);
        target
    }
}

fn supported_texture_formats() -> Vec<TextureFormat> {
    vec![TextureFormat::Rgba8Unorm]
}

fn supported_image_formats() -> Vec<ImageBufferFormat> {
    vec![ImageBufferFormat::Rgba8Unorm]
}

impl TextureRenderer for VelloGpuRenderer {
    type TextureTarget = TextureViewTarget;

    fn create(
        _adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Result<Self, TextureRendererError> {
        Ok(Self::new(device, queue))
    }

    fn supported_texture_formats(&self) -> Vec<TextureFormat> {
        supported_texture_formats()
    }

    fn render_source_into_texture(
        &mut self,
        source: &mut dyn RenderSource,
        target: TextureViewTarget,
    ) -> Result<(), TextureRendererError> {
        let native = self
            .encode_source(source, target.width, target.height, None)
            .map_err(map_texture_renderer_error)?;
        self.render_to_texture_view(&native, &target.view, target.width, target.height)
            .map_err(map_texture_renderer_error)
    }

    fn render_source_texture(
        &mut self,
        source: &mut dyn RenderSource,
        width: u32,
        height: u32,
    ) -> Result<wgpu::Texture, TextureRendererError> {
        self.state
            .check_target_size(width, height)
            .map_err(map_texture_renderer_error)?;
        let native = self
            .encode_source(source, width, height, None)
            .map_err(map_texture_renderer_error)?;
        let texture = create_texture(&self.state.device, width, height);
        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.render_to_texture_view(&native, &texture_view, width, height)
            .map_err(map_texture_renderer_error)?;
        Ok(texture)
    }
}

impl VelloGpuRenderer {
    /// Render a native [`VelloGpuScene`] into an RGBA8 image (unpremultiplied).
    pub fn render_into(
        &mut self,
        scene: &VelloGpuScene,
        width: u32,
        height: u32,
        image: &mut RgbaImage,
    ) -> Result<(), Error> {
        self.state.check_target_size(width, height)?;
        let target = self.ensure_target(width, height);
        let texture_view = target.texture_view().clone();
        let target_texture = target.texture().clone();
        let target_width = target.width();
        let target_height = target.height();
        self.render_to_texture_view(scene, &texture_view, target_width, target_height)?;
        readback_into(
            &self.state.device,
            &self.state.queue,
            &target_texture,
            target_width,
            target_height,
            image,
        )
    }

    /// Render a native [`VelloGpuScene`] and return an RGBA8 image (unpremultiplied).
    pub fn render(
        &mut self,
        scene: &VelloGpuScene,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, Error> {
        let mut image = RgbaImage::new(0, 0);
        self.render_into(scene, width, height, &mut image)?;
        Ok(image)
    }
}

impl ImageRenderer for VelloGpuRenderer {
    fn supported_image_formats(&self) -> Vec<ImageBufferFormat> {
        supported_image_formats()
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
        let texture = <Self as TextureRenderer>::render_source_texture(
            self,
            source,
            target.width,
            target.height,
        )
        .map_err(map_texture_to_image_error)?;
        readback_into_target(&self.state.device, &self.state.queue, &texture, target)
            .map_err(map_readback_image_error)
    }
}

fn readback_into(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    width: u32,
    height: u32,
    image: &mut RgbaImage,
) -> Result<(), Error> {
    read_texture_into(device, queue, texture, width, height, image).map_err(map_readback_error)?;
    unpremultiply_rgba8_in_place(&mut image.data);
    Ok(())
}

fn readback_into_target(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    target: ImageBufferTarget<'_>,
) -> Result<(), ReadbackError> {
    let width = target.width;
    let height = target.height;
    let bytes_per_row = target.bytes_per_row;
    let data = target.data;
    read_texture_into_target(
        device,
        queue,
        texture,
        width,
        height,
        &mut *data,
        bytes_per_row,
    )?;
    unpremultiply_rgba8_target(&mut *data, width, height, bytes_per_row);
    Ok(())
}

fn map_readback_error(err: ReadbackError) -> Error {
    match err {
        ReadbackError::DevicePoll => Error::Internal("device poll failed"),
        ReadbackError::CallbackDropped => Error::Internal("map_async callback dropped"),
        ReadbackError::BufferMap => Error::Internal("buffer map failed"),
        ReadbackError::InvalidTargetStride => Error::Internal("image target row stride too small"),
        ReadbackError::InvalidTargetBuffer => Error::Internal("image target buffer too small"),
    }
}

fn map_texture_renderer_error(error: Error) -> TextureRendererError {
    match error {
        Error::UnboundImage(image) => {
            TextureRendererError::Content(RenderContentError::UnboundImage(image))
        }
        Error::InvalidSource(error) => {
            TextureRendererError::Content(RenderContentError::InvalidSource(error))
        }
        Error::InvalidAttachment(reason) => {
            TextureRendererError::Target(TextureTargetError::InvalidTarget(reason))
        }
        Error::InvalidTargetDimensions => {
            TextureRendererError::Target(TextureTargetError::InvalidTarget(
                "render dimensions must match the texture dimensions",
            ))
        }
        Error::UnsupportedImageBrush => {
            TextureRendererError::Unsupported(RenderUnsupportedError::ImageBrush)
        }
        Error::UnsupportedGlyphBlend => {
            TextureRendererError::Unsupported(RenderUnsupportedError::Glyph)
        }
        Error::Pattern(ImageRendererError::Unsupported(error)) => {
            TextureRendererError::Unsupported(error)
        }
        Error::Pattern(ImageRendererError::Content(error)) => TextureRendererError::Content(error),
        Error::Pattern(error) => TextureRendererError::backend(error),
        Error::UnsupportedBackdropFilter => {
            TextureRendererError::Unsupported(RenderUnsupportedError::BackdropFilter)
        }
        Error::UnsupportedFilter => {
            TextureRendererError::Unsupported(RenderUnsupportedError::Filter)
        }
        Error::UnsupportedMask => TextureRendererError::Unsupported(RenderUnsupportedError::Mask),
        Error::UnsupportedBlurredRoundedRect => {
            TextureRendererError::Unsupported(RenderUnsupportedError::BlurredRoundedRect)
        }
        Error::Target(error) => TextureRendererError::Target(error),
        other => TextureRendererError::backend(other),
    }
}

fn map_texture_to_image_error(error: TextureRendererError) -> ImageRendererError {
    match error {
        TextureRendererError::Content(error) => ImageRendererError::Content(error),
        TextureRendererError::Target(error) => match error {
            TextureTargetError::InvalidTarget(message) => {
                ImageRendererError::Target(ImageTargetError::InvalidTarget(message))
            }
            TextureTargetError::DimensionsTooLarge => {
                ImageRendererError::Target(ImageTargetError::DimensionsTooLarge)
            }
            TextureTargetError::UnsupportedTextureFormat => {
                ImageRendererError::Target(ImageTargetError::UnsupportedTargetFormat)
            }
            TextureTargetError::CreateGpuContext(message) => {
                ImageRendererError::Target(ImageTargetError::InvalidTarget(message))
            }
            TextureTargetError::CreateGpuSurface => {
                ImageRendererError::Target(ImageTargetError::InvalidTarget(
                    "backend could not wrap the texture as a GPU render surface",
                ))
            }
            TextureTargetError::UnsupportedGpuBackend => {
                ImageRendererError::Target(ImageTargetError::InvalidTarget(
                    "no supported GPU backend was available for the supplied wgpu setup",
                ))
            }
            other => ImageRendererError::backend(other),
        },
        TextureRendererError::Unsupported(error) => ImageRendererError::Unsupported(error),
        TextureRendererError::Backend(error) => ImageRendererError::Backend(error),
        other => ImageRendererError::backend(other),
    }
}

fn map_readback_image_error(error: ReadbackError) -> ImageRendererError {
    match error {
        ReadbackError::DevicePoll => ImageRendererError::Readback(GpuReadbackError::DevicePoll),
        ReadbackError::CallbackDropped => {
            ImageRendererError::Readback(GpuReadbackError::CallbackDropped)
        }
        ReadbackError::BufferMap => ImageRendererError::Readback(GpuReadbackError::BufferMap),
        ReadbackError::InvalidTargetStride => {
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target row stride is smaller than the rendered width",
            ))
        }
        ReadbackError::InvalidTargetBuffer => {
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        }
    }
}

/// Vello GPU external images use premultiplied RGBA8 or BGRA8 textures with `TEXTURE_BINDING` usage.
impl imaging_wgpu::TextureImageRenderer for VelloGpuRenderer {
    fn bind_image(
        &mut self,
        image: &imaging::ExternalImage,
        texture: &wgpu::Texture,
    ) -> Result<(), imaging_wgpu::TextureImageError> {
        use imaging_wgpu::TextureImageError;
        imaging_wgpu::validate_image_texture(image, texture)?;
        if image.width() > u32::from(u16::MAX) || image.height() > u32::from(u16::MAX) {
            return Err(TextureImageError::InvalidTexture(
                "external image exceeds the Vello GPU dimension limit",
            ));
        }
        if image.alpha_type() != peniko::ImageAlphaType::AlphaPremultiplied {
            return Err(TextureImageError::UnsupportedAlphaType);
        }
        if !matches!(
            texture.format(),
            TextureFormat::Rgba8Unorm | TextureFormat::Bgra8Unorm
        ) {
            return Err(TextureImageError::UnsupportedFormat);
        }
        if !texture
            .usage()
            .contains(wgpu::TextureUsages::TEXTURE_BINDING)
        {
            return Err(TextureImageError::InvalidTexture(
                "Vello GPU external images require TEXTURE_BINDING usage",
            ));
        }
        if self.state.external_images.contains_key(image) {
            return Err(TextureImageError::AlreadyBound);
        }
        self.state.external_images.insert(
            image.clone(),
            Arc::new(ImageTexture {
                id: self.state.image_registry.allocate_id(),
                binding: ImageTextureBinding::View(
                    texture.create_view(&wgpu::TextureViewDescriptor::default()),
                ),
                may_have_transparency: true,
            }),
        );
        Ok(())
    }
    fn unbind_image(&mut self, image: &imaging::ExternalImage) -> bool {
        self.state.external_images.remove(image).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use imaging::{GlyphStyle, Painter, record::Scene, render::ImageTargetError};
    use imaging_wgpu::HeadlessInitError;
    use kurbo::Rect;
    use peniko::{Blob, Brush, Color, ImageAlphaType, ImageBrush, ImageData, ImageFormat};
    use pollster::block_on;
    use std::sync::Arc;
    use wgpu::Extent3d;

    fn solid_scene(color: Color, width: f64, height: f64) -> Scene {
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(Rect::new(0.0, 0.0, width, height), color)
                .draw();
        }
        scene
    }

    fn assert_solid_rgba_image(image: &RgbaImage, expected: [u8; 4]) {
        assert_eq!(
            image.data.len(),
            usize::try_from(image.width).unwrap() * usize::try_from(image.height).unwrap() * 4
        );
        for (index, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(*pixel, expected, "pixel {index} did not match");
        }
    }

    #[test]
    fn rejects_invalid_texture_sizes_before_allocation() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let limit = renderer.state.device.limits().max_texture_dimension_2d;
        let scene = Scene::new();
        let native = renderer.encode_scene(&scene, 2_u32, 2_u32).unwrap();
        assert!(matches!(
            renderer.render(&native, u32::MAX, 1),
            Err(Error::Target(TextureTargetError::DimensionsTooLarge))
        ));
        assert!(matches!(
            renderer.render_source_texture(&mut &scene, 1, limit + 1),
            Err(TextureRendererError::Target(
                TextureTargetError::DimensionsTooLarge
            ))
        ));
        assert!(matches!(
            renderer.render_source_texture(&mut &scene, 0, 1),
            Err(TextureRendererError::Target(
                TextureTargetError::InvalidTarget(_)
            ))
        ));
    }

    fn try_init_device_and_queue() -> Result<(wgpu::Device, wgpu::Queue), HeadlessInitError> {
        block_on(imaging_wgpu::request_headless_device()).map(|gpu| (gpu.device, gpu.queue))
    }

    fn test_renderer() -> Option<VelloGpuRenderer> {
        if std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() == Ok("no") {
            return None;
        }
        let Ok((device, queue)) = try_init_device_and_queue() else {
            assert!(
                std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() != Ok("yes"),
                "GPU initialization failed"
            );
            return None;
        };
        Some(VelloGpuRenderer::new(device, queue))
    }

    fn retained_image_scene(renderer: &mut VelloGpuRenderer, color: [u8; 4]) -> VelloGpuScene {
        let brush = Brush::Image(ImageBrush::new(ImageData {
            data: Blob::new(Arc::new(color)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        }));
        let mut scene = Scene::new();
        Painter::new(&mut scene).fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), &brush);
        renderer.encode_scene(&scene, 8, 8).unwrap()
    }

    #[test]
    fn external_video_frames_survive_rebinding() {
        use imaging::{ExternalImage, ImageBrush};
        use imaging_wgpu::TextureImageRenderer;

        if std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() == Ok("no") {
            return;
        }
        let Ok(gpu) = block_on(imaging_wgpu::request_headless_device()) else {
            assert!(
                std::env::var("IMAGING_CI_GPU_SUPPORT").as_deref() != Ok("yes"),
                "GPU initialization failed"
            );
            return;
        };
        let features = wgpu::Features::EXTERNAL_TEXTURE;
        if !gpu.adapter.features().contains(features) {
            eprintln!("adapter does not support EXTERNAL_TEXTURE");
            return;
        }
        let (device, queue) = block_on(gpu.adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: features,
            ..Default::default()
        }))
        .unwrap();

        let plane = |format, width, height, pixels: &[u8], bytes_per_row| {
            let size = Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("external video test plane"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                texture.as_image_copy(),
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
                size,
            );
            texture.create_view(&wgpu::TextureViewDescriptor::default())
        };
        let frame = |luma| {
            let y = plane(TextureFormat::R8Unorm, 2, 2, &[luma; 4], 2);
            let uv = plane(TextureFormat::Rg8Unorm, 1, 1, &[80, 160], 2);
            device.create_external_texture(
                &wgpu::ExternalTextureDescriptor {
                    label: Some("external video test frame"),
                    width: 2,
                    height: 2,
                    format: wgpu::ExternalTextureFormat::Nv12,
                    // Return Y, Cb, and Cr in RGB channels to check both planes.
                    yuv_conversion_matrix: [
                        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
                        1.0,
                    ],
                    gamut_conversion_matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                    src_transfer_function: wgpu::ExternalTextureTransferFunction::default(),
                    dst_transfer_function: wgpu::ExternalTextureTransferFunction::default(),
                    sample_transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                    load_transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
                },
                &[&y, &uv],
            )
        };

        let mut renderer = VelloGpuRenderer::new(device.clone(), queue.clone());
        let image = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
        let mut scene = Scene::new();
        Painter::new(&mut scene).draw_image(&image, kurbo::Affine::IDENTITY);
        renderer
            .bind_wgpu_external_texture(&image, &frame(48))
            .unwrap();
        let first = renderer.encode_scene(&scene, 2, 2).unwrap();
        assert!(renderer.unbind_image(&image));
        renderer
            .bind_wgpu_external_texture(&image, &frame(112))
            .unwrap();
        let second = renderer.encode_scene(&scene, 2, 2).unwrap();
        for (encoded, expected) in [(first, [48, 80, 160, 255]), (second, [112, 80, 160, 255])] {
            let pixels = renderer.render(&encoded, 2, 2).unwrap();
            for pixel in pixels.data.as_chunks::<4>().0 {
                assert!(
                    pixel
                        .iter()
                        .zip(expected)
                        .all(|(actual, value)| actual.abs_diff(value) <= 1),
                    "expected {expected:?}, got {pixel:?}"
                );
            }
        }

        let mut scene = Scene::new();
        let mut brush = ImageBrush::new(image);
        brush.sampler.x_extend = peniko::Extend::Repeat;
        Painter::new(&mut scene).draw_image(&brush, kurbo::Affine::IDENTITY);
        let scene = renderer.encode_scene(&scene, 2, 2).unwrap();
        assert!(matches!(
            renderer.render(&scene, 2, 2),
            Err(Error::Render(
                RenderError::UnsupportedExternalTextureSampling(_)
            ))
        ));
    }

    #[test]
    fn nested_masks_convert_composited_color_and_apply_the_transform_once() {
        use imaging::{GroupRef, MaskColorSpace, MaskMode, MaskRef};
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let mut mask = Scene::new();
        let area = Rect::new(0., 0., 4., 4.);
        Painter::new(&mut mask).with_masked_group(
            MaskMode::Luminance {
                color_space: MaskColorSpace::Srgb,
            },
            |inner| inner.fill_rect(area, Color::WHITE),
            |content| {
                content.fill_rect(area, Color::BLACK);
                content.fill_rect(area, Color::from_rgba8(255, 255, 255, 128));
            },
        );
        let mut scene = Scene::new();
        let group = GroupRef::new().with_mask_transformed(
            MaskRef::new(
                MaskMode::Luminance {
                    color_space: MaskColorSpace::LinearSrgb,
                },
                &mask,
            ),
            kurbo::Affine::translate((2., 0.)),
        );
        Painter::new(&mut scene).with_group(group, |p| {
            p.fill_rect(Rect::new(0., 0., 8., 4.), Color::WHITE);
        });
        let encoded = renderer.encode_scene(&scene, 8, 4).unwrap();
        let image = renderer.render(&encoded, 8, 4).unwrap();
        // sRGB 128 over opaque black gives linear coverage 55/255, not 128/255.
        for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
            let expected = if (2..6).contains(&(i % 8)) { 55 } else { 0 };
            assert!(pixel[3].abs_diff(expected) <= 1, "pixel {i}: {pixel:?}");
        }
    }

    #[test]
    fn external_images_retain_bindings_and_sample_live_contents() {
        use imaging::{ExternalImage, ImageBrush};
        use imaging_wgpu::{TextureImageError, TextureImageRenderer};
        if std::env::var("IMAGING_CI_GPU_SUPPORT").is_ok_and(|value| value == "no") {
            return;
        }
        let gpu = try_init_device_and_queue();
        if std::env::var("IMAGING_CI_GPU_SUPPORT").is_ok_and(|value| value == "yes") {
            assert!(gpu.is_ok(), "GPU tests require a device");
        }
        let Ok((device, queue)) = gpu else {
            return;
        };
        let mut renderer = VelloGpuRenderer::new(device.clone(), queue.clone());
        let descriptor = wgpu::TextureDescriptor {
            label: Some("external image test"),
            size: Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        };
        let texture = device.create_texture(&descriptor);
        let write = |pixel: [u8; 4]| {
            queue.write_texture(
                texture.as_image_copy(),
                &pixel.repeat(4),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(8),
                    rows_per_image: None,
                },
                texture.size(),
            );
        };
        write([128, 0, 0, 128]);
        let handle = ExternalImage::new(2, 2, ImageAlphaType::AlphaPremultiplied);
        let brush = ImageBrush::new(handle.clone());
        let mut recording = Scene::new();
        let preview = imaging::ContextRef::slot("live preview", None);
        Painter::new(&mut recording).with_context_ref(preview, |painter| {
            painter.draw_image(&brush, kurbo::Affine::IDENTITY);
        });
        let failure = renderer.encode_scene(&recording, 2, 2).unwrap_err();
        assert!(matches!(failure.error, Error::UnboundImage(_)));
        assert_eq!(failure.contexts, [ContextNote::from(preview)]);
        assert!(matches!(
            renderer.bind_image(&ExternalImage::new(1, 2, handle.alpha_type()), &texture),
            Err(TextureImageError::InvalidTexture(_))
        ));
        renderer.bind_image(&handle, &texture).unwrap();
        assert_eq!(
            renderer.bind_image(&handle, &texture),
            Err(TextureImageError::AlreadyBound)
        );
        let allocation = Arc::downgrade(renderer.state.external_images.get(&handle).unwrap());
        let mut encoded = renderer.encode_scene(&recording, 2, 2).unwrap();
        let mut appended = renderer.encode_scene(&recording, 2, 2).unwrap();
        assert_solid_rgba_image(&renderer.render(&encoded, 2, 2).unwrap(), [255, 0, 0, 128]);
        queue.write_texture(
            texture.as_image_copy(),
            &[128, 0, 0, 128, 0, 0, 128, 128].repeat(2),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: None,
            },
            texture.size(),
        );
        let pattern = ImageBrush::new(handle.clone()).with_sampler(
            peniko::ImageSampler::new()
                .with_extend(peniko::Extend::Repeat)
                .with_quality(peniko::ImageQuality::Low)
                .with_alpha(0.5),
        );
        let mut clipped = Scene::new();
        Painter::new(&mut clipped).with_fill_clip(Rect::new(1.0, 0.0, 3.0, 2.0), |p| {
            p.fill(Rect::new(0.0, 0.0, 4.0, 2.0), &pattern)
                .brush_transform(Some(kurbo::Affine::translate((1.0, 0.0))))
                .composite(imaging::Composite::new(peniko::BlendMode::default(), 0.5))
                .draw();
        });
        let clipped = renderer.encode_scene(&clipped, 4, 2).unwrap();
        let mut pixels = renderer.render(&clipped, 4, 2).unwrap().data;
        // Straight-alpha RGB is unspecified for completely transparent samples.
        for pixel in pixels
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .filter(|pixel| pixel[3] == 0)
        {
            pixel[..3].fill(0);
        }
        assert_eq!(
            pixels,
            [0, 0, 0, 0, 255, 0, 0, 32, 0, 0, 255, 32, 0, 0, 0, 0].repeat(2),
            "external brushes must preserve clip, brush transform, sampling, and alpha"
        );
        drop(clipped);
        drop(pattern);
        let mut masked = Scene::new();
        Painter::new(&mut masked).with_masked_group(
            imaging::MaskMode::Alpha,
            |mask| mask.draw_image(&handle, kurbo::Affine::IDENTITY),
            |content| content.fill_rect(Rect::new(0.0, 0.0, 2.0, 2.0), Color::WHITE),
        );
        let masked = renderer.encode_scene(&masked, 2, 2).unwrap();
        let mut luminance = Scene::new();
        Painter::new(&mut luminance).with_masked_group(
            imaging::MaskMode::Luminance {
                color_space: imaging::MaskColorSpace::Srgb,
            },
            |mask| mask.draw_image(&handle, kurbo::Affine::IDENTITY),
            |content| content.fill_rect(Rect::new(0.0, 0.0, 2.0, 2.0), Color::WHITE),
        );
        let luminance = renderer.encode_scene(&luminance, 2, 2).unwrap();
        // Half-transparent red and blue have equal alpha but different luminance.
        assert_eq!(
            renderer.render(&luminance, 2, 2).unwrap().data,
            [255, 255, 255, 27, 255, 255, 255, 9].repeat(2)
        );
        assert!(renderer.unbind_image(&handle));
        assert!(!renderer.unbind_image(&handle));
        assert!(matches!(
            renderer.encode_scene(&recording, 2, 2),
            Err(SceneRenderError {
                error: Error::UnboundImage(_),
                ..
            })
        ));
        // Rebinding affects new commands without invalidating earlier captured bindings.
        let replacement = device.create_texture(&descriptor);
        queue.write_texture(
            replacement.as_image_copy(),
            &[0_u8, 255, 0, 255].repeat(4),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(8),
                rows_per_image: None,
            },
            replacement.size(),
        );
        renderer.bind_image(&handle, &replacement).unwrap();
        let replacement_allocation =
            Arc::downgrade(renderer.state.external_images.get(&handle).unwrap());
        {
            let mut sink = VelloGpuSceneSink::with_renderer(&mut appended, &mut renderer);
            Painter::new(&mut sink).draw_image(&brush, kurbo::Affine::IDENTITY);
            sink.finish().unwrap();
        }
        renderer.unbind_image(&handle);
        drop(replacement);
        assert_solid_rgba_image(&renderer.render(&appended, 2, 2).unwrap(), [0, 255, 0, 255]);
        drop(appended);
        assert!(
            replacement_allocation.upgrade().is_none(),
            "appended binding is released with its scene"
        );
        drop(recording);
        drop(brush);
        drop(handle);
        write([0, 0, 128, 128]);
        drop(texture);
        assert_solid_rgba_image(&renderer.render(&encoded, 2, 2).unwrap(), [0, 0, 255, 128]);
        assert_solid_rgba_image(
            &renderer.render(&masked, 2, 2).unwrap(),
            [255, 255, 255, 128],
        );
        drop(masked);
        assert_solid_rgba_image(
            &renderer.render(&luminance, 2, 2).unwrap(),
            [255, 255, 255, 9],
        );
        drop(luminance);
        let mut other = VelloGpuRenderer::new(device.clone(), queue.clone());
        assert!(matches!(
            other.render(&encoded, 2, 2),
            Err(Error::WrongRenderer)
        ));
        assert!(
            allocation.upgrade().is_some(),
            "encoded scene retains the binding"
        );
        encoded.reset();
        assert!(
            allocation.upgrade().is_none(),
            "reset releases the unbound resource"
        );
        assert_solid_rgba_image(&renderer.render(&encoded, 2, 2).unwrap(), [0, 0, 0, 0]);
    }

    #[test]
    fn retained_images_survive_cache_clear() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let old = retained_image_scene(&mut renderer, [255, 0, 0, 255]);
        assert_solid_rgba_image(&renderer.render(&old, 8, 8).unwrap(), [255, 0, 0, 255]);
        renderer.clear_cached_images();
        let _new = retained_image_scene(&mut renderer, [0, 0, 255, 255]);
        assert_solid_rgba_image(&renderer.render(&old, 8, 8).unwrap(), [255, 0, 0, 255]);
    }

    #[test]
    fn inline_image_reuses_the_upload_and_keeps_sampling_metadata() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let source = ImageData {
            data: Blob::new(Arc::new([0, 0, 255, 128])),
            format: ImageFormat::Bgra8,
            alpha_type: ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        };
        let brush = ImageBrush::new(source);
        let translucent = brush.clone().with_alpha(0.5);
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.fill_rect(Rect::new(0.0, 0.0, 4.0, 4.0), &brush);
        painter.fill_rect(Rect::new(4.0, 0.0, 8.0, 4.0), &translucent);

        let first = renderer.encode_scene(&scene, 8, 4).unwrap();
        let second = renderer.encode_scene(&scene, 8, 4).unwrap();
        assert_eq!(first.images.len(), 1);
        assert_eq!(second.images.len(), 1);
        let (&id, texture) = first.images.iter().next().unwrap();
        assert!(Arc::ptr_eq(texture, &second.images[&id]));
        let image = renderer.render(&second, 8, 4).unwrap();
        assert_eq!(&image.data[4..8], &[255, 0, 0, 128]);
        assert_eq!(&image.data[20..24], &[255, 0, 0, 64]);
    }

    #[test]
    fn texture_ids_follow_uploads_across_draw_order_changes() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let [a, b] = [red, blue].map(|rgba| ImageData {
            data: Blob::new(Arc::new(rgba)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        });
        let mut encode = |left: &ImageData, right: &ImageData| {
            let mut scene = Scene::new();
            let mut painter = Painter::new(&mut scene);
            painter.draw_image(left, kurbo::Affine::IDENTITY);
            painter.draw_image(right, kurbo::Affine::translate((1.0, 0.0)));
            painter.draw_image(left, kurbo::Affine::translate((2.0, 0.0)));
            renderer.encode_scene(&scene, 3, 1).unwrap()
        };
        let first = encode(&a, &b);
        let second = encode(&b, &a);
        assert_eq!(first.images.len(), 2);
        assert_eq!(second.images.len(), 2);
        for (id, texture) in &first.images {
            assert!(Arc::ptr_eq(texture, &second.images[id]));
        }
        assert_eq!(
            renderer.render(&second, 3, 1).unwrap().data,
            [blue, red, blue].concat()
        );
        assert_eq!(
            renderer.render(&first, 3, 1).unwrap().data,
            [red, blue, red].concat()
        );
    }

    #[test]
    fn retained_images_survive_cache_eviction() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        renderer.state.image_registry = ImageRegistry::new(0);
        let old = retained_image_scene(&mut renderer, [255, 0, 0, 255]);
        assert_solid_rgba_image(&renderer.render(&old, 8, 8).unwrap(), [255, 0, 0, 255]);
        let _new = retained_image_scene(&mut renderer, [0, 0, 255, 255]);
        assert_solid_rgba_image(&renderer.render(&old, 8, 8).unwrap(), [255, 0, 0, 255]);
    }

    #[test]
    fn reset_releases_retained_image_allocations() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let mut scene = retained_image_scene(&mut renderer, [255, 0, 0, 255]);
        let image = Arc::downgrade(scene.images.values().next().unwrap());
        renderer.clear_cached_images();
        assert!(image.upgrade().is_some());
        scene.reset();
        renderer.clear_cached_images();
        assert!(image.upgrade().is_none());
        assert_solid_rgba_image(&renderer.render(&scene, 8, 8).unwrap(), [0; 4]);
    }

    #[test]
    fn unused_images_are_still_evicted() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        renderer.state.image_registry = ImageRegistry::new(0);
        let scene = retained_image_scene(&mut renderer, [255, 0, 0, 255]);
        let image = Arc::downgrade(scene.images.values().next().unwrap());
        drop(scene);
        let _new = retained_image_scene(&mut renderer, [0, 0, 255, 255]);
        assert!(image.upgrade().is_none());
    }

    #[test]
    fn retained_images_reject_a_different_renderer() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let scene = retained_image_scene(&mut renderer, [255, 0, 0, 255]);
        let mut other =
            VelloGpuRenderer::new(renderer.state.device.clone(), renderer.state.queue.clone());
        assert!(matches!(
            other.render(&scene, 8, 8),
            Err(Error::WrongRenderer)
        ));
        assert_solid_rgba_image(&renderer.render(&scene, 8, 8).unwrap(), [255, 0, 0, 255]);
    }

    #[test]
    fn unfinished_image_recording_is_discarded() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let scene = solid_scene(Color::from_rgb8(255, 0, 0), 8.0, 8.0);
        let mut native = renderer.encode_scene(&scene, 8, 8).unwrap();
        {
            let mut sink = VelloGpuSceneSink::with_renderer(&mut native, &mut renderer);
            let brush = ImageBrush::new(ImageData {
                data: Blob::new(Arc::new([0, 0, 255, 255])),
                format: ImageFormat::Rgba8,
                alpha_type: ImageAlphaType::Alpha,
                width: 1,
                height: 1,
            });
            Painter::new(&mut sink).fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), &brush);
        }
        assert!(native.images.is_empty());
        assert_solid_rgba_image(&renderer.render(&native, 8, 8).unwrap(), [0; 4]);
        let next = retained_image_scene(&mut renderer, [0, 0, 255, 255]);
        assert_solid_rgba_image(&renderer.render(&next, 8, 8).unwrap(), [0, 0, 255, 255]);
    }

    #[test]
    fn render_renders_encoded_scene() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 48.0, 48.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let native = renderer.encode_scene(&scene, 48, 48).unwrap();
        let image = renderer.render(&native, 48, 48).unwrap();
        assert_eq!(image.width, 48);
        assert_eq!(image.height, 48);
    }

    #[test]
    fn one_axis_gaussian_blur_renders_in_device_space() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        for (filter_transform, blurred, sharp) in [
            (kurbo::Affine::IDENTITY, (21, 32), (32, 21)),
            (
                kurbo::Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
                (32, 21),
                (21, 32),
            ),
        ] {
            let mut scene = Scene::new();
            Painter::new(&mut scene).with_group(
                imaging::GroupRef::new()
                    .with_filters(&[imaging::Filter::blur_xy(4.0, 0.0)])
                    .with_filter_transform(filter_transform),
                |p| p.fill_rect(Rect::new(24.0, 24.0, 40.0, 40.0), Color::WHITE),
            );
            let native = renderer.encode_scene(&scene, 64, 64).unwrap();
            let image = renderer.render(&native, 64, 64).unwrap();
            let alpha = |(x, y): (usize, usize)| image.data[(y * 64 + x) * 4 + 3];
            assert!(
                alpha(blurred) > 0,
                "the blurred axis must extend past the source"
            );
            assert_eq!(alpha(sharp), 0, "the other axis must remain sharp");
        }
    }

    #[test]
    fn wide_group_respects_renderer_layer_limits() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let (width, height) = (4800_u32, 8_u32);
        let bounds = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        let mut scene = Scene::new();
        let group = imaging::GroupRef::new()
            .with_composite(imaging::Composite::new(peniko::BlendMode::default(), 0.5));
        Painter::new(&mut scene).with_group(group, |p| p.fill_rect(bounds, Color::WHITE));

        let native = renderer.encode_scene(&scene, width, height).unwrap();
        let image = renderer.render(&native, width, height).unwrap();
        assert_solid_rgba_image(&image, [255, 255, 255, 128]);

        let mut memory = VelloGpuRenderer::default_memory_settings();
        memory.layers_config.max_texture_size = SizeU16::new(1024);
        let mut limited = VelloGpuRenderer::new_with_settings(
            renderer.state.device.clone(),
            renderer.state.queue.clone(),
            RenderSettings::default().with_memory_settings(memory),
        );
        let native = limited.encode_scene(&scene, width, height).unwrap();
        assert!(matches!(
            limited.render(&native, width, height),
            Err(Error::Render(RenderError::IntermediateTexture(
                vello_gpu::IntermediateTextureError::TooLarge {
                    max_width: 1024,
                    ..
                }
            )))
        ));
    }

    #[test]
    fn render_source_renders_scene() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 40.0, 40.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let mut source = &scene;
        let image = ImageRenderer::render_source(&mut renderer, &mut source, 40, 40).unwrap();
        assert_eq!(image.width, 40);
        assert_eq!(image.height, 40);
    }

    #[test]
    fn standalone_sink_glyphs_render_without_renderer_resources() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let font = peniko::FontData::new(
            Blob::new(Arc::new(include_bytes!(
                "../../test_assets/fonts/NotoSans-Regular.ttf"
            ))),
            0,
        );

        for style in [
            GlyphStyle::Fill,
            GlyphStyle::Stroke(kurbo::Stroke::new(1.5)),
        ] {
            let mut scene = VelloGpuScene::new(64, 64).unwrap();
            {
                let mut sink = VelloGpuSceneSink::new(&mut scene);
                Painter::new(&mut sink)
                    .glyphs(&font, Color::BLACK)
                    .font_size(40.0)
                    .transform(kurbo::Affine::translate((8.0, 48.0)))
                    .draw(
                        style.as_ref(),
                        [imaging::record::Glyph {
                            id: 36,
                            x: 0.0,
                            y: 0.0,
                        }],
                    );
                sink.finish().unwrap();
            }
            let image = renderer.render(&scene, 64, 64).unwrap();
            assert!(
                image
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|pixel| pixel[3] > 0),
                "standalone glyphs must produce visible pixels for {style:?}"
            );
        }
    }

    fn bitmap_emoji_font() -> (peniko::FontData, u32) {
        let data: &'static [u8] =
            include_bytes!("../../test_assets/fonts/NotoColorEmoji-CBTF-Subset.ttf");
        let glyph = {
            use skrifa::MetadataProvider as _;
            let font = skrifa::FontRef::new(data).unwrap();
            font.charmap().map('\u{2705}').unwrap().to_u32()
        };
        (peniko::FontData::new(Blob::new(Arc::new(data)), 0), glyph)
    }

    fn bitmap_glyph_scene(
        font: &peniko::FontData,
        glyph: u32,
        transform: kurbo::Affine,
        style: GlyphStyle<&kurbo::Stroke>,
    ) -> Scene {
        let mut scene = Scene::new();
        Painter::new(&mut scene)
            .glyphs(font, Color::BLACK)
            .font_size(32.0)
            .transform(transform)
            .draw(
                style,
                [imaging::record::Glyph {
                    id: glyph,
                    x: 0.0,
                    y: 0.0,
                }],
            );
        scene
    }

    #[test]
    fn bitmap_glyphs_render_through_renderer_uploads() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let (font, glyph) = bitmap_emoji_font();
        let stroke = kurbo::Stroke::new(1.5);
        // The rotated run cannot use a glyph atlas, so it must not depend on one.
        for (transform, style) in [
            (kurbo::Affine::translate((8.0, 40.0)), GlyphStyle::Fill),
            (
                kurbo::Affine::translate((8.0, 40.0)),
                GlyphStyle::Stroke(&stroke),
            ),
            (
                kurbo::Affine::translate((24.0, 40.0)) * kurbo::Affine::rotate(0.5),
                GlyphStyle::Fill,
            ),
        ] {
            let scene = bitmap_glyph_scene(&font, glyph, transform, style);
            let expected = imaging_vello_cpu::VelloCpuRenderer::new(48, 48)
                .unwrap()
                .render_scene(&scene, 48, 48)
                .unwrap();
            let native = renderer.encode_scene(&scene, 48, 48).unwrap();
            let actual = renderer.render(&native, 48, 48).unwrap();
            assert!(
                expected
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|[r, g, b, a]| *a > 0 && (r != g || g != b)),
                "the reference render must contain colored emoji pixels"
            );
            // Compare premultiplied channels so near-transparent edge pixels don't dominate.
            let premultiplied = |[r, g, b, a]: [u8; 4]| {
                [r, g, b]
                    .map(|c| u16::from(c) * u16::from(a) / 255)
                    .into_iter()
                    .chain([u16::from(a)])
            };
            let max_difference = expected
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .zip(actual.data.as_chunks::<4>().0)
                .flat_map(|(expected, actual)| {
                    premultiplied(*expected)
                        .zip(premultiplied(*actual))
                        .map(|(expected, actual)| expected.abs_diff(actual))
                })
                .max()
                .unwrap();
            assert!(
                max_difference <= 4,
                "bitmap glyph differs from Vello CPU by {max_difference} for {transform:?}"
            );
        }
    }

    #[test]
    fn standalone_sink_rejects_bitmap_glyphs() {
        let (font, glyph) = bitmap_emoji_font();
        let mut scene = VelloGpuScene::new(48, 48).unwrap();
        let mut sink = VelloGpuSceneSink::new(&mut scene);
        imaging::record::replay(
            &bitmap_glyph_scene(
                &font,
                glyph,
                kurbo::Affine::translate((8.0, 40.0)),
                GlyphStyle::Fill,
            ),
            &mut sink,
        );
        assert!(matches!(sink.finish(), Err(Error::UnsupportedBitmapGlyph)));
    }

    #[test]
    fn destructive_draws_only_affect_their_geometry() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let mut scene = solid_scene(Color::from_rgb8(255, 0, 0), 32.0, 32.0);
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(4.0, 4.0, 12.0, 12.0),
                    Color::from_rgba8(0, 0, 255, 128),
                )
                .composite(imaging::Composite::new(peniko::Compose::Copy.into(), 1.0))
                .draw();
            painter
                .fill(Rect::new(4.5, 18.0, 12.0, 26.0), Color::TRANSPARENT)
                .composite(imaging::Composite::new(peniko::Compose::Copy.into(), 1.0))
                .draw();
            painter
                .stroke(
                    Rect::new(0.0, 0.0, 10.0, 10.0),
                    &kurbo::Stroke::new(4.0),
                    Color::BLACK,
                )
                .transform(kurbo::Affine::translate((18.0, 4.0)))
                .composite(imaging::Composite::new(peniko::Compose::Clear.into(), 1.0))
                .draw();
        }
        let native = renderer.encode_scene(&scene, 32, 32).unwrap();
        let image = renderer.render(&native, 32, 32).unwrap();
        let pixel = |x: usize, y: usize| &image.data[(y * 32 + x) * 4..(y * 32 + x + 1) * 4];
        assert_eq!(pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(6, 6), [0, 0, 255, 128]);
        assert_eq!(pixel(6, 20), [0, 0, 0, 0]);
        assert!(
            (127..=128).contains(&pixel(4, 20)[3]),
            "clip coverage must be applied once"
        );
        assert_eq!(pixel(18, 8), [0, 0, 0, 0]);
        assert_eq!(pixel(23, 9), [255, 0, 0, 255]);
    }

    #[test]
    fn invalid_target_stride_maps_to_image_target_error() {
        assert!(matches!(
            map_readback_image_error(ReadbackError::InvalidTargetStride),
            ImageRendererError::Target(ImageTargetError::InvalidTarget(
                "image target row stride is smaller than the rendered width",
            ))
        ));
    }

    #[test]
    fn invalid_target_buffer_maps_to_image_target_error() {
        assert!(matches!(
            map_readback_image_error(ReadbackError::InvalidTargetBuffer),
            ImageRendererError::Target(ImageTargetError::InvalidTargetBuffer)
        ));
    }

    #[test]
    fn supported_image_formats_are_rgba8_only() {
        assert_eq!(
            supported_image_formats(),
            vec![ImageBufferFormat::Rgba8Unorm]
        );
    }

    #[test]
    fn texture_view_render_smoke() {
        let Ok((device, queue)) = try_init_device_and_queue() else {
            return;
        };
        let mut renderer = VelloGpuRenderer::new(device.clone(), queue.clone());

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 24.0, 24.0),
                    Color::from_rgb8(0xd9, 0x77, 0x06),
                )
                .draw();
        }

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("imaging_vello_gpu target"),
            size: Extent3d {
                width: 24,
                height: 24,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let native = renderer.encode_scene(&scene, 24, 24).unwrap();
        assert!(matches!(
            renderer.render_to_texture_view(&native, &texture_view, 24, 16),
            Err(Error::InvalidTargetDimensions)
        ));
        renderer
            .render_to_texture_view(&native, &texture_view, 24, 24)
            .unwrap();

        let mut image = RgbaImage::new(24, 24);
        read_texture_into(&device, &queue, &texture, 24, 24, &mut image).unwrap();
        assert_solid_rgba_image(&image, [0xd9, 0x77, 0x06, 0xff]);
    }

    #[test]
    fn caller_owned_encoder_renders_when_submitted() {
        let Ok((device, queue)) = try_init_device_and_queue() else {
            return;
        };
        let mut renderer = VelloGpuRenderer::new(device.clone(), queue.clone());

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 24.0, 24.0),
                    Color::from_rgb8(0xd9, 0x77, 0x06),
                )
                .draw();
        }

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("imaging_vello_gpu target"),
            size: Extent3d {
                width: 24,
                height: 24,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let native = renderer.encode_scene(&scene, 24, 24).unwrap();
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        renderer
            .encode_to_texture_view(&native, &texture_view, 24, 24, &mut encoder)
            .unwrap();
        queue.submit([encoder.finish()]);

        let mut image = RgbaImage::new(24, 24);
        read_texture_into(&device, &queue, &texture, 24, 24, &mut image).unwrap();
        assert_solid_rgba_image(&image, [0xd9, 0x77, 0x06, 0xff]);
    }

    #[test]
    fn native_target_preserves_pixels_and_offsets_masked_content() {
        use imaging::{MaskColorSpace, MaskMode};
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let device = renderer.state.device.clone();
        let queue = renderer.state.queue.clone();
        let texture = create_texture(&device, 12, 8);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let background = renderer
            .encode_scene(&solid_scene(Color::BLACK, 12., 8.), 12, 8)
            .unwrap();
        renderer
            .render_to_texture_view(&background, &view, 12, 8)
            .unwrap();

        let mut overlay = Scene::new();
        Painter::new(&mut overlay).with_masked_group(
            MaskMode::Luminance {
                color_space: MaskColorSpace::Srgb,
            },
            |p| p.fill_rect(Rect::new(1., 0., 3., 4.), Color::WHITE),
            |p| p.fill_rect(Rect::new(0., 0., 4., 4.), Color::from_rgba8(255, 0, 0, 128)),
        );
        let overlay = renderer.encode_scene(&overlay, 4, 4).unwrap();
        let depth = renderer
            .state
            .renderer
            .create_depth_texture_view(&vello_gpu::RenderSize {
                width: 12,
                height: 8,
            });
        let target = RenderTarget {
            view: &view,
            depth_view: Some(&depth),
        };
        let mut options = RenderOptions::default();
        options.target_init = vello_gpu::TargetInit::SrcOver;
        options.offset = (3, 2);
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        renderer
            .encode_to_target(&overlay, target, options, &mut encoder)
            .unwrap();
        queue.submit([encoder.finish()]);

        let mut image = RgbaImage::new(12, 8);
        read_texture_into(&device, &queue, &texture, 12, 8, &mut image).unwrap();
        for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % 12, i / 12);
            let red = if (4..6).contains(&x) && (2..6).contains(&y) {
                128
            } else {
                0
            };
            assert_eq!(*pixel, [red, 0, 0, 255], "pixel ({x},{y})");
        }
    }

    #[test]
    fn clear_rectangles_stay_in_target_space_and_do_not_clip_drawing() {
        use vello_gpu::{ClearSettings, RectU16, TargetInit};
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let device = renderer.state.device.clone();
        let queue = renderer.state.queue.clone();
        let texture = create_texture(&device, 8, 4);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let background = renderer
            .encode_scene(&solid_scene(Color::WHITE, 8., 4.), 8, 4)
            .unwrap();
        renderer
            .render_to_texture_view(&background, &view, 8, 4)
            .unwrap();
        let stripe = renderer
            .encode_scene(&solid_scene(Color::BLACK, 4., 4.), 4, 4)
            .unwrap();
        let target = RenderTarget {
            view: &view,
            depth_view: None,
        };
        let rects = [RectU16::new(4, 0, 6, 4)];
        let mut options = RenderOptions::default();
        options.offset = (-2, 0);
        options.target_init = TargetInit::Clear(ClearSettings::Rects {
            color: Color::from_rgb8(0, 0, 255),
            rects: &rects,
        });
        let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
        renderer
            .encode_to_target(&stripe, target, options, &mut encoder)
            .unwrap();
        queue.submit([encoder.finish()]);
        let mut image = RgbaImage::new(8, 4);
        read_texture_into(&device, &queue, &texture, 8, 4, &mut image).unwrap();
        for (i, pixel) in image.data.as_chunks::<4>().0.iter().enumerate() {
            let expected = match i % 8 {
                0..2 => [0, 0, 0, 255],
                4..6 => [0, 0, 255, 255],
                _ => [255; 4],
            };
            assert_eq!(*pixel, expected, "pixel {i}");
        }
    }

    #[test]
    fn native_target_rejects_incompatible_attachments() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };
        let device = renderer.state.device.clone();
        let scene = VelloGpuScene::new(8, 8).unwrap();
        let view =
            create_texture(&device, 8, 8).create_view(&wgpu::TextureViewDescriptor::default());
        let depth = renderer
            .state
            .renderer
            .create_depth_texture_view(&vello_gpu::RenderSize {
                width: 4,
                height: 8,
            });
        for target in [
            RenderTarget {
                view: &view,
                depth_view: Some(&depth),
            },
            RenderTarget {
                view: &view,
                depth_view: Some(&view),
            },
            RenderTarget {
                view: &depth,
                depth_view: None,
            },
        ] {
            let mut encoder = device.create_command_encoder(&CommandEncoderDescriptor::default());
            assert!(matches!(
                renderer.encode_to_target(&scene, target, RenderOptions::default(), &mut encoder),
                Err(Error::InvalidAttachment(_))
            ));
        }
    }

    #[test]
    fn render_source_to_texture_smoke() {
        let Ok((device, queue)) = try_init_device_and_queue() else {
            return;
        };
        let mut renderer = VelloGpuRenderer::new(device.clone(), queue.clone());

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 24.0, 24.0),
                    Color::from_rgb8(0x1d, 0x4e, 0x89),
                )
                .draw();
        }

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("imaging_vello_gpu target"),
            size: Extent3d {
                width: 24,
                height: 24,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut source = &scene;
        TextureRenderer::render_source_into_texture(
            &mut renderer,
            &mut source,
            TextureViewTarget::new(&texture_view, 24, 24),
        )
        .unwrap();

        let mut image = RgbaImage::new(24, 24);
        read_texture_into(&device, &queue, &texture, 24, 24, &mut image).unwrap();
        assert_solid_rgba_image(&image, [0x1d, 0x4e, 0x89, 0xff]);
    }

    #[test]
    fn render_source_texture_returns_independent_texture() {
        let Ok((device, queue)) = try_init_device_and_queue() else {
            return;
        };
        let mut renderer = VelloGpuRenderer::new(device.clone(), queue.clone());

        let first_scene = solid_scene(Color::from_rgb8(0xff, 0x00, 0x00), 8.0, 8.0);
        let second_scene = solid_scene(Color::from_rgb8(0x00, 0xff, 0x00), 8.0, 8.0);

        let mut first_source = &first_scene;
        let first_texture =
            TextureRenderer::render_source_texture(&mut renderer, &mut first_source, 8, 8).unwrap();

        let mut second_source = &second_scene;
        let _second_texture =
            TextureRenderer::render_source_texture(&mut renderer, &mut second_source, 8, 8)
                .unwrap();

        let mut image = RgbaImage::new(8, 8);
        read_texture_into(&device, &queue, &first_texture, 8, 8, &mut image).unwrap();
        assert_solid_rgba_image(&image, [0xff, 0x00, 0x00, 0xff]);
    }

    #[test]
    fn supported_texture_formats_are_rgba8_only() {
        assert_eq!(supported_texture_formats(), vec![TextureFormat::Rgba8Unorm]);
    }

    #[test]
    fn app_owned_wgpu_renders() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 20.0, 20.0),
                    Color::from_rgb8(0xd9, 0x77, 0x06),
                )
                .draw();
        }

        let native = renderer.encode_scene(&scene, 20, 20).unwrap();
        let image = renderer.render(&native, 20, 20).unwrap();
        assert_eq!(image.width, 20);
        assert_eq!(image.height, 20);
    }

    #[test]
    fn native_scene_with_image_brush_survives_resize() {
        let Some(mut renderer) = test_renderer() else {
            return;
        };

        let image = ImageData {
            data: Blob::new(Arc::new([
                0xff, 0x20, 0x20, 0xff, 0x20, 0xff, 0x20, 0xff, 0x20, 0x20, 0xff, 0xff, 0xff, 0xff,
                0x20, 0xff,
            ])),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        };
        let brush = Brush::Image(ImageBrush::new(image));

        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter.fill(Rect::new(0.0, 0.0, 20.0, 20.0), &brush).draw();
        }

        let native = renderer.encode_scene(&scene, 20, 20).unwrap();
        let resize_scene = Scene::new();
        let _ = renderer.encode_scene(&resize_scene, 24, 24).unwrap();

        let image = renderer.render(&native, 20, 20).unwrap();
        assert_eq!(image.width, 20);
        assert_eq!(image.height, 20);
    }
}
