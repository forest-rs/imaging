// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use alloc::sync::Arc;
use core::hash::{Hash, Hasher};

use kurbo::{Affine, Rect};
use peniko::{ImageAlphaType, ImageData};

/// How to scale an image into a destination rectangle.
///
/// All modes except [`Self::Stretch`] preserve the source aspect ratio.
/// [`ImagePlacement`] controls alignment and cropping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFit {
    /// Show the entire image, leaving any unused space untouched.
    #[default]
    Contain,
    /// Cover the destination, cropping any overflow.
    Cover,
    /// Match the destination width.
    FitWidth,
    /// Match the destination height.
    FitHeight,
    /// Keep one local unit per source pixel.
    None,
    /// Contain the image without enlarging it.
    ScaleDown,
    /// Scale each axis independently to fill the destination.
    Stretch,
}

/// Position a raster or external image in local drawing coordinates.
///
/// Pass this to [`crate::Painter::draw_image_in`], or use [`Self::resolve`] to
/// obtain the visible bounds and brush transform for a custom shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImagePlacement {
    destination: Rect,
    fit: ImageFit,
    alignment: (f64, f64),
    source: Option<Rect>,
}

impl From<Rect> for ImagePlacement {
    /// Center the entire image inside the rectangle, preserving its aspect ratio.
    fn from(destination: Rect) -> Self {
        Self::new(destination, ImageFit::Contain)
    }
}

impl ImagePlacement {
    /// Fit the whole image into `destination`, centered on both axes.
    #[must_use]
    pub const fn new(destination: Rect, fit: ImageFit) -> Self {
        Self {
            destination,
            fit,
            alignment: (0.5, 0.5),
            source: None,
        }
    }

    /// Align the image within the destination. Each fraction runs from 0
    /// (left or top) to 1 (right or bottom). For overflowing images, this
    /// chooses which edge stays visible.
    #[must_use]
    pub const fn align(mut self, x: f64, y: f64) -> Self {
        self.alignment = (x, y);
        self
    }

    /// Fit a rectangle in source pixels instead of the whole image.
    ///
    /// This crops the geometry. The original sampler can still read neighboring
    /// pixels across the crop edge when filtering.
    #[must_use]
    pub const fn source(mut self, source: Rect) -> Self {
        self.source = Some(source);
        self
    }

    /// Return the visible rectangle and the transform from image pixels to local coordinates.
    ///
    /// Returns `None` for non-positive or non-finite rectangles, a source outside
    /// the image, alignment outside `0..=1`, or an unrepresentable transform.
    #[must_use]
    pub fn resolve<'a>(self, image: impl Into<ImageRef<'a>>) -> Option<(Rect, Affine)> {
        let image = image.into();
        let pixels = image.bounds();
        let src = self.source.unwrap_or(pixels);
        let dst = self.destination;
        let (ax, ay) = self.alignment;
        if !pixels.contains_rect(src)
            || !dst.is_finite()
            || src.width() <= 0.
            || src.height() <= 0.
            || dst.width() <= 0.
            || dst.height() <= 0.
            || !(0.0..=1.0).contains(&ax)
            || !(0.0..=1.0).contains(&ay)
        {
            return None;
        }

        let x = dst.width() / src.width();
        let y = dst.height() / src.height();
        let uniform = |scale| (scale, scale);
        let (sx, sy) = match self.fit {
            ImageFit::Contain => uniform(x.min(y)),
            ImageFit::Cover => uniform(x.max(y)),
            ImageFit::FitWidth => (x, x),
            ImageFit::FitHeight => (y, y),
            ImageFit::None => (1., 1.),
            ImageFit::ScaleDown => uniform(x.min(y).min(1.)),
            ImageFit::Stretch => (x, y),
        };
        let width = src.width() * sx;
        let height = src.height() * sy;
        let left = dst.x0 + (dst.width() - width) * ax;
        let top = dst.y0 + (dst.height() - height) * ay;
        let transform = Affine::new([sx, 0., 0., sy, left - src.x0 * sx, top - src.y0 * sy]);
        let visible = Rect::new(left, top, left + width, top + height).intersect(dst);
        (transform.is_finite() && visible.width() > 0. && visible.height() > 0.)
            .then_some((visible, transform))
    }
}

/// A renderer-bound image with stable identity and immutable pixel metadata.
///
/// Clones identify the same image; separately created handles identify different images even
/// when their metadata matches. Renderers bind resources to these handles explicitly. A handle
/// does not contain pixels or keep a renderer alive. Unsupported or unbound images are errors.
///
/// The bound resource's contents may change between renders. Callers must finish writing it
/// before rendering a scene that samples it, using the renderer's GPU queue for ordering.
#[derive(Clone, Debug)]
pub struct ExternalImage(Arc<ExternalImageInfo>);

#[derive(Debug)]
struct ExternalImageInfo {
    width: u32,
    height: u32,
    alpha_type: ImageAlphaType,
}

impl ExternalImage {
    /// Create an unbound handle. Dimensions must be nonzero when used in a scene.
    #[must_use]
    pub fn new(width: u32, height: u32, alpha_type: ImageAlphaType) -> Self {
        Self(Arc::new(ExternalImageInfo {
            width,
            height,
            alpha_type,
        }))
    }

    /// Width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.0.width
    }

    /// Height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.0.height
    }

    /// Encoding of alpha in the bound pixels.
    #[must_use]
    pub fn alpha_type(&self) -> ImageAlphaType {
        self.0.alpha_type
    }
}

impl PartialEq for ExternalImage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
impl Eq for ExternalImage {}
impl Hash for ExternalImage {
    fn hash<H: Hasher>(&self, state: &mut H) {
        core::ptr::hash(Arc::as_ptr(&self.0), state);
    }
}

/// An image used by a brush or [`crate::Painter::draw_image`].
#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    /// Immutable, shared raster pixels.
    Raster(ImageData),
    /// A resource bound by the renderer.
    External(ExternalImage),
}

/// Borrowed image input, without cloning pixel data or handles.
///
/// Both dimensions must be nonzero when used as a paint source.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum ImageRef<'a> {
    /// Immutable, shared raster pixels.
    Raster(&'a ImageData),
    /// A resource bound by the renderer.
    External(&'a ExternalImage),
}

impl Image {
    /// Borrow this image.
    #[must_use]
    pub fn as_ref(&self) -> ImageRef<'_> {
        match self {
            Self::Raster(image) => ImageRef::Raster(image),
            Self::External(image) => ImageRef::External(image),
        }
    }
    /// Width in pixels.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.as_ref().width()
    }
    /// Height in pixels.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.as_ref().height()
    }
}

impl ImageRef<'_> {
    pub(crate) fn bounds(self) -> Rect {
        Rect::new(0., 0., f64::from(self.width()), f64::from(self.height()))
    }

    /// Clone this image into an owned input.
    #[must_use]
    pub fn to_owned(self) -> Image {
        match self {
            Self::Raster(image) => Image::Raster(image.clone()),
            Self::External(image) => Image::External(image.clone()),
        }
    }
    /// Width in pixels.
    #[must_use]
    pub fn width(self) -> u32 {
        match self {
            Self::Raster(image) => image.width,
            Self::External(image) => image.width(),
        }
    }
    /// Height in pixels.
    #[must_use]
    pub fn height(self) -> u32 {
        match self {
            Self::Raster(image) => image.height,
            Self::External(image) => image.height(),
        }
    }
}

impl From<ImageData> for Image {
    fn from(image: ImageData) -> Self {
        Self::Raster(image)
    }
}
impl From<ExternalImage> for Image {
    fn from(image: ExternalImage) -> Self {
        Self::External(image)
    }
}
impl<'a> From<&'a Image> for ImageRef<'a> {
    fn from(image: &'a Image) -> Self {
        image.as_ref()
    }
}
impl<'a> From<&'a ImageData> for ImageRef<'a> {
    fn from(image: &'a ImageData) -> Self {
        Self::Raster(image)
    }
}
impl<'a> From<&'a ExternalImage> for ImageRef<'a> {
    fn from(image: &'a ExternalImage) -> Self {
        Self::External(image)
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;
    use crate::{Painter, record::Scene};

    #[test]
    fn fit_modes_map_pixels_to_local_coordinates() {
        let image = ExternalImage::new(4, 2, ImageAlphaType::Alpha);
        let dst = Rect::new(10., 20., 18., 28.);
        for (fit, sx, sy, left, top) in [
            (ImageFit::Contain, 2., 2., 10., 22.),
            (ImageFit::Cover, 4., 4., 6., 20.),
            (ImageFit::FitHeight, 4., 4., 6., 20.),
            (ImageFit::FitWidth, 2., 2., 10., 22.),
            (ImageFit::None, 1., 1., 12., 23.),
            (ImageFit::ScaleDown, 1., 1., 12., 23.),
            (ImageFit::Stretch, 2., 4., 10., 20.),
        ] {
            let (visible, transform) = ImagePlacement::new(dst, fit).resolve(&image).unwrap();
            assert_eq!(
                transform,
                Affine::new([sx, 0., 0., sy, left, top]),
                "{fit:?}"
            );
            assert_eq!(
                visible,
                Rect::new(left, top, left + sx * 4., top + sy * 2.).intersect(dst)
            );
        }
        let small = Rect::new(0., 0., 2., 2.);
        assert_eq!(
            ImagePlacement::new(small, ImageFit::ScaleDown).resolve(&image),
            ImagePlacement::from(small).resolve(&image)
        );
    }

    #[test]
    fn offset_crop_and_alignment_keep_the_original_image() {
        let image = ExternalImage::new(32, 32, ImageAlphaType::AlphaPremultiplied);
        let dst = Rect::new(8., 12., 16., 20.);
        let placement = ImagePlacement::new(dst, ImageFit::Cover)
            .source(Rect::new(4., 6., 8., 14.))
            .align(0., 1.);
        let (visible, transform) = placement.resolve(&image).unwrap();
        assert_eq!(visible, dst);
        assert_eq!(transform * kurbo::Point::new(4., 10.), dst.origin());
        assert_eq!(
            transform * kurbo::Point::new(8., 14.),
            kurbo::Point::new(16., 20.)
        );
        let mut scene = Scene::new();
        Painter::new(&mut scene).draw_image_in(&image, placement);
        assert!(scene.has_external_images());
        assert_eq!(scene.commands().len(), 1);
        scene.validate().unwrap();
    }

    #[test]
    fn empty_images_and_invalid_placements_do_not_emit_commands() {
        let image = ExternalImage::new(4, 2, ImageAlphaType::Alpha);
        let dst = Rect::new(1., 2., 3., 4.);
        let mut scene = Scene::new();
        let mut painter = Painter::new(&mut scene);
        painter.draw_image_in(&ExternalImage::new(0, 2, ImageAlphaType::Alpha), dst);
        painter.draw_image_in(&image, Rect::ZERO);
        painter.draw_image_in(&image, Rect::new(1., 0., 0., 1.));
        painter.draw_image_in(&image, Rect::new(1., 0., f64::INFINITY, 1.));
        painter.draw_image_in(&image, ImagePlacement::from(dst).align(0., f64::NAN));
        painter.draw_image_in(
            &image,
            ImagePlacement::from(dst).source(Rect::new(0., 0., 5., 1.)),
        );
        assert!(scene.is_empty());
    }
}
