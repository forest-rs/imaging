// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Small backend-facing rendering traits.
//!
//! This module provides a minimal integration seam for higher layers that want to render semantic
//! `imaging` content without committing to a specific backend API up front.
//!
//! The core ideas are:
//! - [`RenderSource`] abstracts "something that can paint into a sink".
//! - [`ImageRenderer`] renders a source into caller-owned image buffers.

use crate::{PaintSink, RgbaImage, record, validation::ValidatingSink};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::mem::{Discriminant, discriminant};
use kurbo::{Affine, Vec2};
use peniko::{ImageAlphaType, ImageData, ImageFormat};

/// Process-local identity of an immutable raster image, without owning the pixels.
///
/// Cloned images share a key. Different blobs or different interpretations of the
/// same bytes have distinct keys. Sampling, placement and opacity belong to each
/// draw and are independent of this key. Do not persist it or use it for live
/// [`crate::ExternalImage`] contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ImageDataKey {
    blob_id: u64,
    format: Discriminant<ImageFormat>,
    alpha_type: Discriminant<ImageAlphaType>,
    width: u32,
    height: u32,
}

impl From<&ImageData> for ImageDataKey {
    fn from(image: &ImageData) -> Self {
        // Keep this match exhaustive so new Peniko fields require an identity decision.
        let ImageData {
            data,
            format,
            alpha_type,
            width,
            height,
        } = image;
        Self {
            blob_id: data.id(),
            format: discriminant(format),
            alpha_type: discriminant(alpha_type),
            width: *width,
            height: *height,
        }
    }
}

/// A source of drawing commands that can paint into any [`PaintSink`].
///
/// This abstracts over both retained recordings like [`record::Scene`] and immediate command
/// producers like closures.
pub trait RenderSource {
    /// Validate this source before rendering, when validation is meaningful.
    ///
    /// This is primarily a retained-scene preflight hook. Streaming/immediate sources typically
    /// use the default implementation, which assumes no up-front validation step is available.
    fn validate(&self) -> Result<(), record::ValidateError> {
        Ok(())
    }

    /// Emit drawing commands into the provided sink.
    fn paint_into(&mut self, sink: &mut dyn PaintSink);

    /// Paint after [`Self::validate`] succeeds, checking commands produced on the fly.
    ///
    /// Renderers call `validate` before preparing their output target, then call this method
    /// once. An immediate source may emit a valid prefix before returning an error. A retained
    /// scene replays directly because preflight already checked all of its commands.
    fn paint_after_validation(
        &mut self,
        sink: &mut dyn PaintSink,
    ) -> Result<(), record::ValidateError> {
        let mut validating = ValidatingSink::new(sink);
        self.paint_into(&mut validating);
        validating.finish()
    }
}

impl RenderSource for record::Scene {
    fn validate(&self) -> Result<(), record::ValidateError> {
        self.validate()
    }

    fn paint_into(&mut self, sink: &mut dyn PaintSink) {
        record::replay(self, sink);
    }

    fn paint_after_validation(
        &mut self,
        sink: &mut dyn PaintSink,
    ) -> Result<(), record::ValidateError> {
        self.paint_into(sink);
        Ok(())
    }
}

impl RenderSource for &record::Scene {
    fn validate(&self) -> Result<(), record::ValidateError> {
        record::Scene::validate(self)
    }

    fn paint_into(&mut self, sink: &mut dyn PaintSink) {
        record::replay(self, sink);
    }

    fn paint_after_validation(
        &mut self,
        sink: &mut dyn PaintSink,
    ) -> Result<(), record::ValidateError> {
        self.paint_into(sink);
        Ok(())
    }
}

impl<F> RenderSource for F
where
    F: FnMut(&mut dyn PaintSink),
{
    fn paint_into(&mut self, sink: &mut dyn PaintSink) {
        self(sink);
    }
}

/// A backend failure with the authored drawing scopes active at the failing command.
#[derive(Debug)]
pub struct SceneRenderError<E> {
    /// The original backend error.
    pub error: E,
    /// Authored scopes from outermost to innermost.
    ///
    /// Failures outside command translation can leave this empty. Shared validation
    /// errors carry their own context in the original error.
    pub contexts: Vec<record::ContextNote>,
}

impl<E> From<E> for SceneRenderError<E> {
    fn from(error: E) -> Self {
        Self {
            error,
            contexts: Vec::new(),
        }
    }
}

impl<E: core::fmt::Display> core::fmt::Display for SceneRenderError<E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Display::fmt(&self.error, f)?;
        for context in &self.contexts {
            write!(f, "\n  {context}")?;
            if let Some(source) = &context.source {
                write!(f, " @ {}:{}:{}", source.file, source.line, source.column)?;
            }
        }
        Ok(())
    }
}

impl<E: core::error::Error + 'static> core::error::Error for SceneRenderError<E> {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// Shared source/content failures surfaced by renderer traits.
#[derive(Debug)]
#[non_exhaustive]
pub enum RenderContentError {
    /// The source failed shared validation before or during painting.
    InvalidSource(record::ValidateError),
    /// An external image has no binding on the active renderer.
    UnboundImage(crate::ExternalImage),
    /// The backend could not decode or use the supplied font data.
    InvalidFontData,
    /// A glyph identifier could not be represented by the backend.
    InvalidGlyphId,
}

impl core::fmt::Display for RenderContentError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidSource(error) => core::fmt::Display::fmt(error, f),
            Self::UnboundImage(image) => {
                write!(
                    f,
                    "external image ({} × {}) has no renderer binding",
                    image.width(),
                    image.height()
                )
            }
            Self::InvalidFontData => f.write_str("backend could not decode font data"),
            Self::InvalidGlyphId => f.write_str("backend could not represent a glyph identifier"),
        }
    }
}

impl core::error::Error for RenderContentError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::InvalidSource(error) => Some(error),
            Self::InvalidFontData | Self::InvalidGlyphId | Self::UnboundImage(_) => None,
        }
    }
}

/// Shared unsupported-feature failures surfaced by renderer traits.
#[derive(Debug)]
#[non_exhaustive]
pub enum RenderUnsupportedError {
    /// The renderer cannot disable edge antialiasing for an individual draw.
    AntiAliasing,
    /// An image brush was encountered on a backend that cannot render it.
    ImageBrush,
    /// The renderer cannot realize this scene pattern within its limits.
    Pattern,
    /// The backend cannot sample renderer-bound external images.
    ExternalImage,
    /// A filter configuration could not be translated for the active backend.
    Filter,
    /// The active backend cannot render the requested backdrop filters.
    BackdropFilter,
    /// A mask mode or masking primitive is unsupported by the active backend.
    Mask,
    /// Glyph rendering requested a blend mode or transform unsupported by the active backend.
    Glyph,
    /// A blurred rounded-rect primitive is unsupported by the active backend.
    BlurredRoundedRect,
    /// The source used clip/group nesting the active backend cannot represent.
    UnbalancedLayerStack,
}

impl core::fmt::Display for RenderUnsupportedError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ExternalImage => f.write_str("backend does not support external images"),
            Self::AntiAliasing => f.write_str("backend cannot disable antialiasing per draw"),
            Self::Pattern => f.write_str("backend does not support this scene pattern"),
            Self::ImageBrush => f.write_str("backend does not support image brushes"),
            Self::Filter => f.write_str("backend does not support this filter"),
            Self::BackdropFilter => f.write_str("backend does not support this backdrop filter"),
            Self::Mask => f.write_str("backend does not support this mask"),
            Self::Glyph => f.write_str("backend does not support this glyph operation"),
            Self::BlurredRoundedRect => {
                f.write_str("backend does not support this blurred rounded rect operation")
            }
            Self::UnbalancedLayerStack => {
                f.write_str("scene uses clip/group nesting unsupported by this backend")
            }
        }
    }
}

impl core::error::Error for RenderUnsupportedError {}

/// Shared GPU readback failures surfaced by image renderers.
#[derive(Debug)]
#[non_exhaustive]
pub enum GpuReadbackError {
    /// A GPU readback required for image output failed while polling the device.
    DevicePoll,
    /// A GPU readback callback was dropped before completing.
    CallbackDropped,
    /// A GPU readback buffer could not be mapped.
    BufferMap,
}

impl core::fmt::Display for GpuReadbackError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::DevicePoll => f.write_str("wgpu device poll failed during readback"),
            Self::CallbackDropped => {
                f.write_str("wgpu readback callback dropped before completion")
            }
            Self::BufferMap => f.write_str("wgpu readback buffer map failed"),
        }
    }
}

impl core::error::Error for GpuReadbackError {}

/// Image-target-specific failures surfaced by image renderers.
#[derive(Debug)]
#[non_exhaustive]
pub enum ImageTargetError {
    /// The supplied image target is not compatible with the renderer output.
    InvalidTarget(&'static str),
    /// The requested render dimensions exceed backend limits.
    DimensionsTooLarge,
    /// The backend could not map the caller target format to its native image output.
    UnsupportedTargetFormat,
    /// The caller-provided image buffer is too small or otherwise invalid.
    InvalidTargetBuffer,
}

impl core::fmt::Display for ImageTargetError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidTarget(message) => f.write_str(message),
            Self::DimensionsTooLarge => f.write_str("render dimensions exceed backend limits"),
            Self::UnsupportedTargetFormat => {
                f.write_str("backend does not support the requested target format")
            }
            Self::InvalidTargetBuffer => {
                f.write_str("target buffer is too small or otherwise invalid")
            }
        }
    }
}

impl core::error::Error for ImageTargetError {}

/// Check that a nonempty RGBA8 render target fits in an [`RgbaImage`].
///
/// This checks the byte count before allocation. Individual renderers can
/// impose smaller limits, for example the maximum size of a GPU texture.
pub fn validate_rgba8_size(width: u32, height: u32) -> Result<(), ImageTargetError> {
    if width == 0 || height == 0 {
        return Err(ImageTargetError::InvalidTarget(
            "render dimensions must be nonzero",
        ));
    }
    crate::checked_rgba_image_len(width, height)
        .map(|_| ())
        .ok_or(ImageTargetError::DimensionsTooLarge)
}

/// Pixel format for caller-owned image buffers consumed by [`ImageRenderer`].
///
/// Formats ending in `Srgb` request sRGB-encoded color channels. Other formats
/// specify storage and preserve the renderer's output encoding. For example,
/// the CPU renderers return an opaque sRGB gray of 128 as 128 in [`Self::Rgba8Unorm`].
/// Normalized integer storage alone does not imply linear-light color.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ImageBufferFormat {
    /// Unpremultiplied RGBA8 in the renderer’s output encoding.
    Rgba8Unorm,
    /// Unpremultiplied RGBA8 in sRGB space.
    Rgba8UnormSrgb,
    /// Unpremultiplied BGRA8 in the renderer’s output encoding.
    Bgra8Unorm,
    /// Unpremultiplied BGRA8 in sRGB space.
    Bgra8UnormSrgb,
    /// Packed 10/10/10/2 RGBA in the renderer’s output encoding.
    Rgb10a2Unorm,
    /// Unpremultiplied RGBA16 normalized unsigned integer.
    Rgba16Unorm,
    /// Unpremultiplied RGBA16 floating point.
    Rgba16Float,
}

impl ImageBufferFormat {
    /// Return the size in bytes for one pixel in this format.
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8Unorm
            | Self::Rgba8UnormSrgb
            | Self::Bgra8Unorm
            | Self::Bgra8UnormSrgb
            | Self::Rgb10a2Unorm => 4,
            Self::Rgba16Unorm | Self::Rgba16Float => 8,
        }
    }
}

/// Shared image-rendering error type for image renderers.
#[derive(Debug)]
#[non_exhaustive]
pub enum ImageRendererError {
    /// Source/content-related failure.
    Content(RenderContentError),
    /// Caller target-related failure.
    Target(ImageTargetError),
    /// Unsupported-feature failure.
    Unsupported(RenderUnsupportedError),
    /// GPU readback failure.
    Readback(GpuReadbackError),
    /// Backend-specific rendering error.
    Backend(Box<dyn core::error::Error + Send + Sync + 'static>),
}

impl ImageRendererError {
    /// Box a backend-specific error value.
    #[must_use]
    pub fn backend(error: impl core::error::Error + Send + Sync + 'static) -> Self {
        Self::Backend(Box::new(error))
    }
}

impl core::fmt::Display for ImageRendererError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Content(error) => core::fmt::Display::fmt(error, f),
            Self::Target(error) => core::fmt::Display::fmt(error, f),
            Self::Unsupported(error) => core::fmt::Display::fmt(error, f),
            Self::Readback(error) => core::fmt::Display::fmt(error, f),
            Self::Backend(error) => core::fmt::Display::fmt(error, f),
        }
    }
}

impl core::error::Error for ImageRendererError {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::Content(error) => Some(error),
            Self::Target(error) => Some(error),
            Self::Unsupported(error) => Some(error),
            Self::Readback(error) => Some(error),
            Self::Backend(error) => Some(error.as_ref()),
        }
    }
}

/// Borrowed caller-owned image target.
#[derive(Debug)]
pub struct ImageBufferTarget<'a> {
    /// Pixel bytes in the target format's native packing.
    pub data: &'a mut [u8],
    /// Target width in pixels.
    pub width: u32,
    /// Target height in pixels.
    pub height: u32,
    /// Target row stride in bytes.
    pub bytes_per_row: usize,
    /// Target pixel format.
    pub format: ImageBufferFormat,
}

impl<'a> ImageBufferTarget<'a> {
    /// Wrap a caller-owned [`RgbaImage`] as an image target.
    #[must_use]
    pub fn from_rgba_image(image: &'a mut RgbaImage) -> Self {
        let width = image.width;
        Self {
            data: image.data.as_mut_slice(),
            width,
            height: image.height,
            bytes_per_row: usize::try_from(width)
                .expect("image width should fit in usize")
                .checked_mul(4)
                .expect("image row bytes should fit in usize"),
            format: ImageBufferFormat::Rgba8Unorm,
        }
    }
}

/// Copy a tightly packed [`RgbaImage`] into a caller-owned target buffer.
pub fn copy_rgba_image(
    image: &RgbaImage,
    target: ImageBufferTarget<'_>,
) -> Result<(), ImageRendererError> {
    let width_bytes = usize::try_from(image.width)
        .expect("image width should fit in usize")
        .checked_mul(4)
        .expect("image row bytes should fit in usize");
    if target.width != image.width || target.height != image.height {
        return Err(ImageRendererError::Target(ImageTargetError::InvalidTarget(
            "image target dimensions do not match renderer output",
        )));
    }
    if target.bytes_per_row < width_bytes {
        return Err(ImageRendererError::Target(ImageTargetError::InvalidTarget(
            "image target row stride is smaller than the rendered width",
        )));
    }
    if target.format != ImageBufferFormat::Rgba8Unorm {
        return Err(ImageRendererError::Target(
            ImageTargetError::UnsupportedTargetFormat,
        ));
    }
    let required_len = target
        .bytes_per_row
        .checked_mul(usize::try_from(target.height).expect("image height should fit in usize"))
        .expect("image target byte length should fit in usize");
    if target.data.len() < required_len {
        return Err(ImageRendererError::Target(ImageTargetError::InvalidTarget(
            "image target buffer is too small for the requested dimensions",
        )));
    }

    for (src, dst) in image
        .data
        .chunks_exact(width_bytes)
        .zip(target.data.chunks_exact_mut(target.bytes_per_row))
    {
        dst[..width_bytes].copy_from_slice(src);
    }
    Ok(())
}

/// Renderer capability for producing RGBA8 image results from a [`RenderSource`].
///
/// The source is erased behind `&mut dyn RenderSource`, and backends map their concrete failures
/// into the shared [`ImageRendererError`] type.
pub trait ImageRenderer {
    /// Return the image buffer formats this renderer can write directly.
    fn supported_image_formats(&self) -> Vec<ImageBufferFormat>;

    /// Render a source into a caller-provided image buffer.
    ///
    /// Renderers should treat the target as a fresh output and may clear or overwrite any
    /// existing contents before drawing. Call [`RenderSource::validate`] before clearing a
    /// direct target, then [`RenderSource::paint_after_validation`] to check streaming commands.
    /// A streaming validation error can leave a direct target partially drawn.
    fn render_source_into(
        &mut self,
        source: &mut dyn RenderSource,
        target: ImageBufferTarget<'_>,
    ) -> Result<(), ImageRendererError>;

    /// Render a source and return a newly allocated RGBA8 image.
    fn render_source(
        &mut self,
        source: &mut dyn RenderSource,
        width: u32,
        height: u32,
    ) -> Result<RgbaImage, ImageRendererError> {
        validate_rgba8_size(width, height).map_err(ImageRendererError::Target)?;
        let mut image = RgbaImage::new(width, height);
        self.render_source_into(source, ImageBufferTarget::from_rgba_image(&mut image))?;
        Ok(image)
    }
}

/// A renderer's most recently rasterized scene tile.
///
/// Use one cache per renderer session. A repeated tile can reuse its pixels at
/// the same resolution across differently positioned draws. Tiles containing
/// external images always need fresh pixels.
#[derive(Debug, Default)]
pub struct RasterBrushCache {
    last: Option<Box<(crate::Pattern, ImageData)>>,
}

impl RasterBrushCache {
    /// Prepare a Peniko brush for a renderer that supports repeating images.
    ///
    /// Solid colors, gradients and raster images pass through unchanged. Handle any
    /// renderer-bound external images before calling this helper. For a scene pattern,
    /// `make_renderer` creates an independent renderer for one isolated tile at the
    /// scale of the transformed tile axes. An axis over 4096 pixels is rejected before
    /// allocation. On success `brush_transform` maps the resulting pixel coordinates
    /// onto the exact authored grid, including a nonzero tile origin.
    pub fn resolve<R: ImageRenderer>(
        &mut self,
        brush: crate::BrushRef<'_>,
        transform: Affine,
        brush_transform: &mut Option<Affine>,
        make_renderer: impl FnOnce(u16, u16) -> R,
    ) -> Result<peniko::Brush, ImageRendererError> {
        let crate::BrushRef::Pattern(pattern) = brush else {
            return brush.as_raster().map(|paint| paint.to_owned()).ok_or(
                ImageRendererError::Unsupported(RenderUnsupportedError::ExternalImage),
            );
        };
        let placement = brush_transform.unwrap_or(Affine::IDENTITY);
        let tile = pattern.tile();
        let [a, b, c, d, _, _] = (transform * placement).as_coeffs();
        let extent = Vec2::new(
            Vec2::new(a, b).hypot() * tile.width(),
            Vec2::new(c, d).hypot() * tile.height(),
        )
        .ceil();
        let unsupported = || ImageRendererError::Unsupported(RenderUnsupportedError::Pattern);
        if !extent.is_finite()
            || extent.x > 4096.
            || extent.y > 4096.
            || tile.width() <= 0.
            || tile.height() <= 0.
        {
            return Err(unsupported());
        }
        let size = Vec2::new(extent.x.max(1.), extent.y.max(1.));
        let pixel_to_tile = Affine::translate(tile.origin().to_vec2())
            * Affine::scale_non_uniform(tile.width() / size.x, tile.height() / size.y);
        let to_pixels = pixel_to_tile.inverse();
        if !to_pixels.is_finite() {
            return Err(unsupported());
        }
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "integer tile dimensions in 1..=4096"
        )]
        let (width, height) = (size.x as u16, size.y as u16);
        let adjusted = placement * pixel_to_tile;
        if !adjusted.is_finite() {
            return Err(unsupported());
        }
        let repeat = |image| {
            peniko::Brush::Image(peniko::ImageBrush::new(image).with_extend(peniko::Extend::Repeat))
        };
        if let Some((cached, pixels)) = self.last.as_deref()
            && core::ptr::eq(cached.scene(), pattern.scene())
            && pixels.width == u32::from(width)
            && pixels.height == u32::from(height)
        {
            *brush_transform = Some(adjusted);
            return Ok(repeat(pixels.clone()));
        }
        let mut source =
            |sink: &mut dyn PaintSink| record::replay_transformed(pattern.scene(), sink, to_pixels);
        let pixels =
            make_renderer(width, height).render_source(&mut source, width.into(), height.into())?;
        let image = ImageData {
            data: peniko::Blob::from(pixels.data),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: pixels.width,
            height: pixels.height,
        };
        if !pattern.has_external_images() {
            self.last = Some(Box::new((pattern.clone(), image.clone())));
        }
        *brush_transform = Some(adjusted);
        Ok(repeat(image))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FillRef, GroupRef, Painter, StrokeRef, record::Scene};
    use kurbo::Rect;
    use peniko::Color;

    #[test]
    fn image_key_equality_matches_peniko_image_data() {
        let image = ImageData {
            data: alloc::vec![0; 16].into(),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 2,
            height: 2,
        };
        let images = [
            image.clone(),
            image.clone(),
            ImageData {
                data: alloc::vec![0; 16].into(),
                ..image.clone()
            },
            ImageData {
                format: ImageFormat::Bgra8,
                ..image.clone()
            },
            ImageData {
                alpha_type: ImageAlphaType::AlphaPremultiplied,
                ..image.clone()
            },
            ImageData {
                width: 1,
                ..image.clone()
            },
            ImageData { height: 1, ..image },
        ];
        for a in &images {
            for b in &images {
                assert_eq!(
                    ImageDataKey::from(a) == ImageDataKey::from(b),
                    a == b,
                    "{a:?} vs {b:?}"
                );
            }
        }
    }

    #[derive(Default)]
    struct CountingSink {
        fills: usize,
    }

    impl PaintSink for CountingSink {
        fn push_clip(&mut self, _clip: crate::ClipRef<'_>) {}

        fn pop_clip(&mut self) {}

        fn push_group(&mut self, _group: GroupRef<'_>) {}

        fn pop_group(&mut self) {}

        fn fill(&mut self, _draw: FillRef<'_>) {
            self.fills += 1;
        }

        fn stroke(&mut self, _draw: StrokeRef<'_>) {}

        fn glyph_run(
            &mut self,
            _draw: crate::GlyphRunRef<'_>,
            _glyphs: &mut dyn Iterator<Item = record::Glyph>,
        ) {
        }

        fn blurred_rounded_rect(&mut self, _draw: crate::BlurredRoundedRect) {}
    }

    #[test]
    fn scene_render_source_replays_commands() {
        let mut scene = Scene::new();
        {
            let mut painter = Painter::new(&mut scene);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 16.0, 16.0),
                    Color::from_rgb8(0x2a, 0x6f, 0xdb),
                )
                .draw();
        }

        let mut sink = CountingSink::default();
        let mut source = &scene;
        source.paint_into(&mut sink);
        assert_eq!(sink.fills, 1);
    }

    #[test]
    fn closure_render_source_paints_into_sink() {
        let mut sink = CountingSink::default();
        let mut source = |sink: &mut dyn PaintSink| {
            let mut painter = Painter::new(sink);
            painter
                .fill(
                    Rect::new(0.0, 0.0, 12.0, 12.0),
                    Color::from_rgb8(0xd9, 0x77, 0x06),
                )
                .draw();
        };

        source.paint_into(&mut sink);
        assert_eq!(sink.fills, 1);
    }
}
