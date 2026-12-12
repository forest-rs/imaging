// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use crate::{Image, ImageRef, record::Scene};
use alloc::{boxed::Box, sync::Arc};
use kurbo::Rect;
use peniko::color::{AlphaColor, ColorSpace, DynamicColor, OpaqueColor, Srgb};
use peniko::{Gradient, ImageSampler};

/// Image content and sampling parameters for a fill, stroke, or glyph run.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageBrush {
    /// Image to sample.
    pub image: Image,
    /// Sampling and opacity parameters.
    pub sampler: ImageSampler,
}

/// Borrowed image content and sampling parameters.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ImageBrushRef<'a> {
    /// Image to sample.
    pub image: ImageRef<'a>,
    /// Sampling and opacity parameters.
    pub sampler: ImageSampler,
}

impl ImageBrush {
    /// Create an image brush with default sampling parameters.
    #[must_use]
    pub fn new(image: impl Into<Image>) -> Self {
        Self {
            image: image.into(),
            sampler: ImageSampler::default(),
        }
    }
    /// Set sampling parameters for this image.
    #[must_use]
    pub fn with_sampler(mut self, sampler: ImageSampler) -> Self {
        self.sampler = sampler;
        self
    }
    /// Borrow this brush.
    #[must_use]
    pub fn as_ref(&self) -> ImageBrushRef<'_> {
        ImageBrushRef {
            image: self.image.as_ref(),
            sampler: self.sampler,
        }
    }
}

impl<'a> ImageBrushRef<'a> {
    /// Clone this brush into an owned input.
    #[must_use]
    pub fn to_owned(self) -> ImageBrush {
        ImageBrush {
            image: self.image.to_owned(),
            sampler: self.sampler,
        }
    }
    /// Borrow raster pixels and sampling parameters, if this is a raster image.
    #[must_use]
    pub fn as_raster(self) -> Option<peniko::ImageBrushRef<'a>> {
        match self.image {
            ImageRef::Raster(image) => Some(peniko::ImageBrush {
                image,
                sampler: self.sampler,
            }),
            ImageRef::External(_) => None,
        }
    }
}

impl<'a> From<&'a ImageBrush> for ImageBrushRef<'a> {
    fn from(image: &'a ImageBrush) -> Self {
        image.as_ref()
    }
}
impl<'a, T: ?Sized> From<&'a T> for ImageBrushRef<'a>
where
    &'a T: Into<ImageRef<'a>>,
{
    fn from(image: &'a T) -> Self {
        Self {
            image: image.into(),
            sampler: ImageSampler::default(),
        }
    }
}
impl<'a, T> From<&'a peniko::ImageBrush<T>> for ImageBrushRef<'a>
where
    &'a T: Into<ImageRef<'a>>,
{
    fn from(image: &'a peniko::ImageBrush<T>) -> Self {
        Self {
            image: (&image.image).into(),
            sampler: image.sampler,
        }
    }
}
impl<'a> From<peniko::ImageBrushRef<'a>> for ImageBrushRef<'a> {
    fn from(image: peniko::ImageBrushRef<'a>) -> Self {
        Self {
            image: image.image.into(),
            sampler: image.sampler,
        }
    }
}

/// A scene repeated in both axes as a brush for fills, strokes and glyphs.
///
/// Each tile starts transparent, is isolated from its neighbors and is clipped to
/// the tile rectangle in scene coordinates. The tile repeats at integer multiples
/// of its width and height. The draw's brush transform maps this grid into the
/// shape's local coordinates. Clones share the immutable recording.
///
/// ```
/// use imaging::{Painter, Pattern, kurbo::Rect, peniko::Color, record::Scene};
///
/// let mut stripes = Scene::new();
/// Painter::new(&mut stripes).fill_rect(Rect::new(0., 0., 2., 4.), Color::BLACK);
/// let pattern = Pattern::new(stripes, Rect::new(0., 0., 4., 4.));
/// let mut scene = Scene::new();
/// Painter::new(&mut scene).fill_rect(Rect::new(0., 0., 100., 60.), &pattern);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern(Arc<PatternData>);

#[derive(Debug, PartialEq)]
struct PatternData {
    scene: Scene,
    tile: Rect,
    validation_error: Option<Box<crate::validation::ValidationError>>,
    has_external_images: bool,
}

impl Pattern {
    /// Repeat the part of `scene` inside `tile`. Both dimensions must be positive and finite.
    ///
    /// The immutable recording is checked once here. A validation failure is
    /// reported with the enclosing draw's context when validating that draw.
    #[must_use]
    pub fn new(scene: Scene, tile: Rect) -> Self {
        // The recording is immutable. Walking it at every reference would multiply
        // validation work at each level of a nested, shared pattern.
        let validation_error = scene.validate().err().map(Box::new);
        let has_external_images = validation_error.is_none() && scene.has_external_images();
        Self(Arc::new(PatternData {
            scene,
            tile,
            validation_error,
            has_external_images,
        }))
    }

    /// The shared recording in tile coordinates.
    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.0.scene
    }

    pub(crate) fn validation_error(&self) -> Option<&crate::validation::ValidationError> {
        self.0.validation_error.as_deref()
    }

    pub(crate) fn has_external_images(&self) -> bool {
        self.0.has_external_images
    }

    /// The clip and repeat period in tile coordinates.
    #[must_use]
    pub fn tile(&self) -> Rect {
        self.0.tile
    }
}

impl From<Pattern> for Brush {
    fn from(pattern: Pattern) -> Self {
        Self::Pattern(pattern)
    }
}

impl<'a> From<&'a Pattern> for BrushRef<'a> {
    fn from(pattern: &'a Pattern) -> Self {
        Self::Pattern(pattern)
    }
}

/// Owned paint used by retained scenes.
#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    /// Solid color.
    Solid(peniko::Color),
    /// A gradient with at least one stop. Stop offsets must be finite, in `0..=1`, and
    /// nondecreasing. Equal offsets can express a hard edge.
    ///
    /// A [CSS linear gradient] can have stops before 0% or after 100%. Once the CSS stop
    /// positions are resolved, a positive span between the first and last stops can be
    /// represented by using those points as the gradient endpoints and expressing the
    /// intermediate offsets as fractions of that span. For a [repeating gradient], this
    /// also sets the origin and length of the repeat.
    ///
    /// For example, on a horizontal line from x = 0 to x = 100, red at -25% and blue at
    /// 50% give a 75-unit repeat starting at x = -25.
    ///
    /// ```rust
    /// use imaging::peniko::{Color, Extend, Gradient};
    ///
    /// let gradient = Gradient::new_linear((-25.0, 0.0), (50.0, 0.0))
    ///     .with_stops([
    ///         (0.0, Color::from_rgb8(255, 0, 0)),
    ///         (1.0, Color::from_rgb8(0, 0, 255)),
    ///     ])
    ///     .with_extend(Extend::Repeat);
    /// ```
    ///
    /// [CSS linear gradient]: https://www.w3.org/TR/css-images-3/#color-stop-fixup
    /// [repeating gradient]: https://www.w3.org/TR/css-images-3/#repeating-gradients
    Gradient(Gradient),
    /// Raster or external image.
    Image(ImageBrush),
    /// A repeating scene tile.
    Pattern(Pattern),
}

/// Borrowed paint accepted by streaming drawing commands.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum BrushRef<'a> {
    /// Solid color.
    Solid(peniko::Color),
    /// A borrowed gradient with the stop requirements described by [`Brush::Gradient`].
    Gradient(&'a Gradient),
    /// Raster or external image.
    Image(ImageBrushRef<'a>),
    /// A repeating scene tile.
    Pattern(&'a Pattern),
}

impl Default for Brush {
    fn default() -> Self {
        Self::Solid(peniko::Color::TRANSPARENT)
    }
}
impl Brush {
    /// Borrow this paint without cloning its resources.
    #[must_use]
    pub fn as_ref(&self) -> BrushRef<'_> {
        match self {
            Self::Solid(color) => BrushRef::Solid(*color),
            Self::Gradient(gradient) => BrushRef::Gradient(gradient),
            Self::Image(image) => BrushRef::Image(image.as_ref()),
            Self::Pattern(pattern) => BrushRef::Pattern(pattern),
        }
    }
}
impl<'a> BrushRef<'a> {
    /// Clone this paint into an owned input.
    #[must_use]
    pub fn to_owned(self) -> Brush {
        match self {
            Self::Solid(color) => Brush::Solid(color),
            Self::Gradient(gradient) => Brush::Gradient(gradient.clone()),
            Self::Image(image) => Brush::Image(image.to_owned()),
            Self::Pattern(pattern) => Brush::Pattern(pattern.clone()),
        }
    }
    /// Borrow Peniko paint when it contains raster pixels or no image.
    ///
    /// Scene patterns and external images require renderer preparation and return `None`.
    #[must_use]
    pub fn as_raster(self) -> Option<peniko::BrushRef<'a>> {
        Some(match self {
            Self::Solid(color) => peniko::BrushRef::Solid(color),
            Self::Gradient(gradient) => peniko::BrushRef::Gradient(gradient),
            Self::Image(image) => peniko::BrushRef::Image(image.as_raster()?),
            Self::Pattern(_) => return None,
        })
    }
}

impl<'a> From<&'a Brush> for BrushRef<'a> {
    fn from(brush: &'a Brush) -> Self {
        brush.as_ref()
    }
}
impl<'a> From<&'a Gradient> for BrushRef<'a> {
    fn from(gradient: &'a Gradient) -> Self {
        Self::Gradient(gradient)
    }
}
impl From<Gradient> for Brush {
    fn from(gradient: Gradient) -> Self {
        Self::Gradient(gradient)
    }
}
impl From<ImageBrush> for Brush {
    fn from(image: ImageBrush) -> Self {
        Self::Image(image)
    }
}
impl<'a> From<ImageBrushRef<'a>> for BrushRef<'a> {
    fn from(image: ImageBrushRef<'a>) -> Self {
        Self::Image(image)
    }
}
impl<'a> From<&'a ImageBrush> for BrushRef<'a> {
    fn from(image: &'a ImageBrush) -> Self {
        Self::Image(image.as_ref())
    }
}
impl<'a> From<&'a peniko::ImageBrush> for BrushRef<'a> {
    fn from(image: &'a peniko::ImageBrush) -> Self {
        Self::Image(image.into())
    }
}
impl<'a> From<peniko::ImageBrushRef<'a>> for BrushRef<'a> {
    fn from(image: peniko::ImageBrushRef<'a>) -> Self {
        Self::Image(image.into())
    }
}
impl<'a> From<peniko::BrushRef<'a>> for BrushRef<'a> {
    fn from(brush: peniko::BrushRef<'a>) -> Self {
        match brush {
            peniko::BrushRef::Solid(color) => Self::Solid(color),
            peniko::BrushRef::Gradient(gradient) => Self::Gradient(gradient),
            peniko::BrushRef::Image(image) => Self::Image(image.into()),
        }
    }
}
impl<'a> From<&'a peniko::Brush> for BrushRef<'a> {
    fn from(brush: &'a peniko::Brush) -> Self {
        peniko::BrushRef::from(brush).into()
    }
}
impl From<peniko::Brush> for Brush {
    fn from(brush: peniko::Brush) -> Self {
        match brush {
            peniko::Brush::Solid(color) => Self::Solid(color),
            peniko::Brush::Gradient(gradient) => Self::Gradient(gradient),
            peniko::Brush::Image(image) => Self::Image(ImageBrush {
                image: image.image.into(),
                sampler: image.sampler,
            }),
        }
    }
}

macro_rules! color_conversions {
    ($target:ty) => {
        impl<CS: ColorSpace> From<AlphaColor<CS>> for $target {
            fn from(color: AlphaColor<CS>) -> Self {
                Self::Solid(color.convert())
            }
        }
        impl<CS: ColorSpace> From<OpaqueColor<CS>> for $target {
            fn from(color: OpaqueColor<CS>) -> Self {
                Self::Solid(color.with_alpha(1.0).convert())
            }
        }
        impl From<DynamicColor> for $target {
            fn from(color: DynamicColor) -> Self {
                Self::Solid(color.to_alpha_color::<Srgb>())
            }
        }
        impl<CS: ColorSpace> From<&AlphaColor<CS>> for $target {
            fn from(color: &AlphaColor<CS>) -> Self {
                (*color).into()
            }
        }
        impl<CS: ColorSpace> From<&OpaqueColor<CS>> for $target {
            fn from(color: &OpaqueColor<CS>) -> Self {
                (*color).into()
            }
        }
        impl From<&DynamicColor> for $target {
            fn from(color: &DynamicColor) -> Self {
                (*color).into()
            }
        }
    };
}
color_conversions!(Brush);
color_conversions!(BrushRef<'_>);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ExternalImage, Painter,
        record::{self, Scene},
    };
    use kurbo::Affine;
    use peniko::ImageAlphaType;

    #[test]
    fn patterns_validate_the_tile_and_report_nested_contexts() {
        use crate::validation::ValidationErrorKind;
        let rect = Rect::new(0., 0., 4., 4.);
        for invalid in [
            Rect::ZERO,
            Rect::new(3., 0., 1., 1.),
            Rect::new(-f64::MAX, 0., f64::MAX, 1.),
        ] {
            let mut scene = Scene::new();
            Painter::new(&mut scene).fill_rect(rect, &Pattern::new(Scene::new(), invalid));
            assert_eq!(
                scene.validate().unwrap_err().kind,
                ValidationErrorKind::InvalidPatternTile
            );
        }
        let mut tile = Scene::new();
        Painter::new(&mut tile).with_context("stripe", None, |p| {
            p.fill_rect(Rect::new(0., 0., f64::NAN, 1.), peniko::Color::BLACK);
        });
        let mut scene = Scene::new();
        Painter::new(&mut scene).with_context("wall", None, |p| {
            p.fill_rect(rect, &Pattern::new(tile, rect));
        });
        let err = scene.validate().unwrap_err();
        assert_eq!(err.contexts.len(), 1);
        let ValidationErrorKind::InvalidPattern(inner) = err.kind else {
            panic!("expected tile error");
        };
        assert_eq!(inner.contexts.len(), 1);
        assert!(matches!(inner.kind, ValidationErrorKind::NonFinite { .. }));
    }

    #[test]
    fn external_image_identity_and_sampling_survive_recording_and_replay() {
        let image = ExternalImage::new(2, 3, ImageAlphaType::AlphaPremultiplied);
        assert_eq!(image, image.clone());
        assert_ne!(image, ExternalImage::new(2, 3, image.alpha_type()));
        let brush = ImageBrush::new(image.clone()).with_sampler(
            ImageSampler::new()
                .with_extend(peniko::Extend::Repeat)
                .with_alpha(0.5),
        );
        let mut scene = Scene::new();
        Painter::new(&mut scene).draw_image(&brush, Affine::translate((4.0, 5.0)));
        drop(brush);
        assert!(scene.has_external_images());
        scene.validate().unwrap();
        let mut copy = Scene::new();
        record::replay(&scene, &mut copy);
        assert_eq!(scene, copy);
        let record::Command::Draw(id) = copy.commands()[0] else {
            panic!("expected draw");
        };
        let record::Draw::Fill {
            brush: Brush::Image(brush),
            shape: record::Geometry::Rect(rect),
            ..
        } = copy.draw_op(id)
        else {
            panic!("expected image fill");
        };
        assert_eq!(brush.image, Image::External(image));
        assert_eq!(brush.sampler.alpha, 0.5);
        assert_eq!(brush.sampler.x_extend, peniko::Extend::Repeat);
        assert_eq!(rect.width(), 2.0);
        assert_eq!(rect.height(), 3.0);
        assert!(brush.as_ref().as_raster().is_none());
    }
}
