// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

#![allow(
    unsafe_code,
    reason = "Skia Ganesh interop needs raw wgpu-hal handle access in the gpu modules"
)]

//! Skia backend for `imaging`.
//!
//! This crate provides a CPU raster renderer that consumes `imaging::record::Scene` or native
//! Skia draw targets and produces an RGBA8 image buffer using Skia.
//!
//! Masks use native Skia layers on raster canvases, GPU canvases, and recorded pictures.
//! The rendered mask's alpha or luminance modulates the filtered content before compositing.
//! Foreground and backdrop graphs use native Skia image filters. The group transform
//! places the filter region and primitives. Both graphs run before the group mask and
//! isolated clip. Unsupported configurations, including blends without source-over
//! compositing, return [`Error::UnsupportedFilter`] or [`Error::UnsupportedBackdropFilter`].
//!
//! # Render A Recorded Scene
//!
//! Record commands into [`imaging::record::Scene`], then hand the scene to [`SkiaCpuRenderer`].
//!
//! ```no_run
//! use imaging::{Painter, record};
//! use imaging_skia::SkiaCpuRenderer;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_skia::SceneRenderError> {
//!     let paint = Brush::Solid(Color::from_rgb8(0x2a, 0x6f, 0xdb));
//!     let mut scene = record::Scene::new();
//!
//!     {
//!         let mut painter = Painter::new(&mut scene);
//!         painter.fill_rect(Rect::new(0.0, 0.0, 128.0, 128.0), &paint);
//!     }
//!
//!     let mut renderer = SkiaCpuRenderer::new();
//!     let image = renderer.render_scene(&scene, 128, 128)?;
//!     assert_eq!(image.data.len(), 128 * 128 * 4);
//!     Ok(())
//! }
//! ```
//!
//! # Draw Into An Existing `Canvas`
//!
//! If you already have a Skia canvas, wrap it with [`SkCanvasSink`] and stream commands directly.
//! This example uses `skia-safe = "0.158"` to create the canvas.
//!
//! ```no_run
//! use imaging::Painter;
//! use imaging_skia::SkCanvasSink;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//! use skia_safe::surfaces;
//!
//! fn main() -> Result<(), imaging_skia::Error> {
//!     let paint = Brush::Solid(Color::from_rgb8(0x1d, 0x4e, 0x89));
//!     let mut surface = surfaces::raster_n32_premul((128, 128)).unwrap();
//!
//!     {
//!         let mut sink = SkCanvasSink::new(surface.canvas());
//!         let mut painter = Painter::new(&mut sink);
//!         painter.fill_rect(Rect::new(0.0, 0.0, 128.0, 128.0), &paint);
//!         sink.finish()?;
//!     }
//!
//!     Ok(())
//! }
//! ```
//!
//! # Record A `SkPicture`
//!
//! Use [`SkPictureRecorderSink`] when you want Skia's native retained recording format.
//!
//! ```no_run
//! use imaging::Painter;
//! use imaging_skia::SkPictureRecorderSink;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_skia::Error> {
//!     let paint = Brush::Solid(Color::from_rgb8(0x7c, 0x3a, 0xed));
//!     let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 128.0, 128.0));
//!
//!     {
//!         let mut painter = Painter::new(&mut sink);
//!         painter.fill_rect(Rect::new(16.0, 16.0, 112.0, 112.0), &paint);
//!     }
//!
//!     let picture = sink.finish_picture()?;
//!     assert_eq!(picture.cull_rect().right, 128.0);
//!     Ok(())
//! }
//! ```
//!
//! # Render A Native `SkPicture`
//!
//! If you already have a recorded picture, hand it directly to [`SkiaCpuRenderer`].
//!
//! ```no_run
//! use imaging::Painter;
//! use imaging_skia::{SkPictureRecorderSink, SkiaCpuRenderer};
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! fn main() -> Result<(), imaging_skia::Error> {
//!     let paint = Brush::Solid(Color::from_rgb8(0xd9, 0x77, 0x06));
//!     let mut sink = SkPictureRecorderSink::new(Rect::new(0.0, 0.0, 128.0, 128.0));
//!
//!     {
//!         let mut painter = Painter::new(&mut sink);
//!         painter.fill_rect(Rect::new(16.0, 16.0, 112.0, 112.0), &paint);
//!     }
//!
//!     let picture = sink.finish_picture()?;
//!     let mut renderer = SkiaCpuRenderer::new();
//!     let image = renderer.render_picture(&picture, 128, 128)?;
//!     assert_eq!(image.data.len(), 128 * 128 * 4);
//!     Ok(())
//! }
//! ```
//!
//! # GPU Rendering
//!
//! Enable the `gpu` feature when you want Skia Ganesh rendering through app-owned `wgpu`
//! handles. [`SkiaRenderer`] reuses the current backend selected by `wgpu` and renders
//! native [`skia_safe::Picture`] values into caller-owned `wgpu::Texture` targets while also
//! supporting RGBA8 image output.
//!
//! ```no_run
//! # #[cfg(feature = "gpu")]
//! # {
//! use imaging::{Painter, record};
//! use imaging_skia::SkiaRenderer;
//! use imaging::kurbo::Rect;
//! use imaging::peniko::{Brush, Color};
//!
//! # let adapter: imaging_skia::wgpu::Adapter = todo!();
//! # let device: imaging_skia::wgpu::Device = todo!();
//! # let queue: imaging_skia::wgpu::Queue = todo!();
//! # let texture: imaging_skia::wgpu::Texture = todo!();
//! let mut scene = record::Scene::new();
//! {
//!     let mut painter = Painter::new(&mut scene);
//!     painter.fill_rect(
//!         Rect::new(0.0, 0.0, 128.0, 128.0),
//!         &Brush::Solid(Color::from_rgb8(0x2a, 0x6f, 0xdb)),
//!     );
//! }
//!
//! let mut renderer = SkiaRenderer::new(adapter, device, queue)?;
//! let picture = renderer.encode_scene(&scene, 128, 128)?;
//! renderer.render_picture_to_texture(&picture, &texture)?;
//! # }
//! # Ok::<(), imaging_skia::Error>(())
//! ```

#![cfg_attr(not(feature = "gpu"), deny(unsafe_code))]
#![cfg_attr(not(test), warn(unused_crate_dependencies))]

mod brushes;
mod caches;
#[cfg(test)]
mod context_tests;
#[cfg(all(feature = "gpu", windows))]
mod d3d;
mod filter_graph;
mod filters;
#[cfg(feature = "gpu")]
mod ganesh;
mod geometry;
#[cfg(feature = "gpu")]
mod gpu_readback;
#[cfg(feature = "gpu")]
mod gpu_renderer;
#[cfg(all(feature = "gpu", any(target_os = "macos", target_os = "ios")))]
mod metal;
mod renderer;
mod sinks;
mod target;
#[cfg(test)]
mod tests;
mod text;
#[cfg(all(feature = "gpu", not(any(target_os = "macos", target_os = "ios"))))]
mod vulkan;

use imaging::{
    record::ValidateError,
    render::{ImageTargetError, RenderContentError, RenderUnsupportedError},
};
#[cfg(feature = "gpu")]
use imaging_wgpu::TextureTargetError;
#[cfg(feature = "gpu")]
use skia_safe as sk;

pub use caches::{SkiaCacheConfig, SkiaCaches, SkiaConfig};
#[cfg(feature = "gpu")]
pub use gpu_renderer::SkiaRenderer;
pub use renderer::SkiaCpuRenderer;

/// A Skia scene failure with authored context when a command could be attributed.
pub type SceneRenderError = imaging::render::SceneRenderError<Error>;
pub use sinks::{SkCanvasSink, SkPictureRecorderSink};
pub use text::SkiaFontCache;
#[cfg(feature = "gpu")]
pub use wgpu;

/// Errors that can occur when rendering via Skia.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The source failed shared paint validation.
    InvalidSource(ValidateError),
    /// The requested image target is empty or exceeds renderer limits.
    Target(ImageTargetError),
    /// No supported Ganesh backend was available for the active platform or `wgpu` backend.
    #[cfg(feature = "gpu")]
    UnsupportedGpuBackend,
    /// A Ganesh backend context could not be created from the supplied `wgpu` handles.
    #[cfg(feature = "gpu")]
    CreateGpuContext(&'static str),
    /// A caller-owned GPU texture could not be wrapped as a Skia surface.
    #[cfg(feature = "gpu")]
    CreateGpuSurface,
    /// Ganesh failed to flush or submit the surface. Discard the rendered contents.
    #[cfg(feature = "gpu")]
    FlushGpuSurface(sk::gpu::FlushError),
    /// The target texture format cannot be represented through Skia Ganesh.
    #[cfg(feature = "gpu")]
    UnsupportedGpuTextureFormat,
    /// The caller-owned GPU texture is not usable as a Skia render target.
    #[cfg(feature = "gpu")]
    InvalidGpuTextureTarget(&'static str),
    /// The target image buffer format cannot be represented through Skia.
    UnsupportedImageTargetFormat,
    /// This renderer cannot sample externally bound images.
    UnsupportedExternalImage,
    /// A filter configuration could not be translated.
    UnsupportedFilter,
    /// The requested backdrop filters cannot be rendered.
    UnsupportedBackdropFilter,
    /// A glyph run used a per-glyph transform unsupported by this backend.
    UnsupportedGlyphTransform,
    /// Font bytes could not be loaded by Skia.
    InvalidFontData,
    /// A glyph identifier could not be represented by Skia's glyph type.
    InvalidGlyphId,
    /// An internal invariant was violated.
    Internal(&'static str),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            #[cfg(feature = "gpu")]
            Self::UnsupportedGpuBackend => {
                core::fmt::Display::fmt(&TextureTargetError::UnsupportedGpuBackend, f)
            }
            #[cfg(feature = "gpu")]
            Self::CreateGpuContext(message) => {
                write!(f, "could not create a Skia GPU context: {message}")
            }
            #[cfg(feature = "gpu")]
            Self::CreateGpuSurface => {
                core::fmt::Display::fmt(&TextureTargetError::CreateGpuSurface, f)
            }
            #[cfg(feature = "gpu")]
            Self::FlushGpuSurface(err) => {
                write!(f, "could not flush or submit the Skia GPU surface: {err}")
            }
            #[cfg(feature = "gpu")]
            Self::UnsupportedGpuTextureFormat => {
                core::fmt::Display::fmt(&TextureTargetError::UnsupportedTextureFormat, f)
            }
            #[cfg(feature = "gpu")]
            Self::InvalidGpuTextureTarget(message) => {
                write!(f, "invalid Skia GPU texture target: {message}")
            }
            Self::InvalidSource(err) => core::fmt::Display::fmt(err, f),
            Self::Target(err) => core::fmt::Display::fmt(err, f),
            Self::UnsupportedImageTargetFormat => {
                core::fmt::Display::fmt(&ImageTargetError::UnsupportedTargetFormat, f)
            }
            Self::UnsupportedExternalImage => {
                core::fmt::Display::fmt(&RenderUnsupportedError::ExternalImage, f)
            }
            Self::UnsupportedFilter => core::fmt::Display::fmt(&RenderUnsupportedError::Filter, f),
            Self::UnsupportedBackdropFilter => {
                core::fmt::Display::fmt(&RenderUnsupportedError::BackdropFilter, f)
            }
            Self::UnsupportedGlyphTransform => {
                f.write_str("Skia does not support this per-glyph transform")
            }
            Self::InvalidFontData => {
                core::fmt::Display::fmt(&RenderContentError::InvalidFontData, f)
            }
            Self::InvalidGlyphId => core::fmt::Display::fmt(&RenderContentError::InvalidGlyphId, f),
            Self::Internal(message) => write!(f, "Skia renderer error: {message}"),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            #[cfg(feature = "gpu")]
            Self::FlushGpuSurface(err) => Some(err),
            Self::InvalidSource(err) => Some(err),
            Self::Target(err) => Some(err),
            _ => None,
        }
    }
}
