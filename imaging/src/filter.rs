// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Filter effects applied to the isolated contents of a group.

mod graph;
mod validate;

pub use graph::{
    ColorChannel, ColorMatrix, CompositeOperator, EdgeMode, FilterColorSpace, FilterEffects,
    FilterEffectsRef, FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind,
    FilterStep, LightSource, LinearFilterChain, MorphologyOperator, TransferFunction,
    TurbulenceKind,
};
pub use validate::FilterGraphError;

use kurbo::{Affine, Vec2};

/// Description of a filter effect applied to an isolated group.
///
/// Coordinates and standard deviations use the same `f64` precision as [`kurbo`] geometry.
/// Offsets must be finite; standard deviations must be finite and nonnegative.
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Filter {
    /// Fill the group output with a solid color (aka `feFlood`).
    ///
    /// This ignores the group's source content. It is still affected by the group's isolated clip.
    Flood {
        /// Flood color.
        color: peniko::Color,
    },
    /// Gaussian blur with separate X/Y standard deviation values in user space.
    ///
    /// [`crate::GroupRef::filter_transform`] maps the blur kernel to destination coordinates.
    Blur {
        /// Standard deviation along the X axis (in user space units).
        std_deviation_x: f64,
        /// Standard deviation along the Y axis (in user space units).
        std_deviation_y: f64,
        /// Sampling outside the source bounds.
        edge_mode: EdgeMode,
    },
    /// Apply a color transform to the group's unpremultiplied sRGB and alpha channels.
    ColorMatrix {
        /// Row-major 4×5 matrix. The final column is the additive RGBA term.
        coefficients: [f32; 20],
    },
    /// Drop shadow under the source content.
    DropShadow {
        /// Shadow offset along the X axis (in user space units).
        dx: f64,
        /// Shadow offset along the Y axis (in user space units).
        dy: f64,
        /// Blur standard deviation along the X axis (in user space units).
        std_deviation_x: f64,
        /// Blur standard deviation along the Y axis (in user space units).
        std_deviation_y: f64,
        /// Shadow color.
        color: peniko::Color,
    },
    /// Translate the group output by a vector (aka `feOffset`).
    ///
    /// [`crate::GroupRef::filter_transform`] maps this vector to destination coordinates.
    /// Translation in that transform does not affect the vector.
    Offset {
        /// Offset along the X axis (in user space units).
        dx: f64,
        /// Offset along the Y axis (in user space units).
        dy: f64,
    },
}

impl Filter {
    /// Whether the effect can produce coverage from a fully transparent input.
    pub(crate) fn can_paint_transparent_black(&self) -> bool {
        match self {
            Self::Flood { .. } => true,
            // For transparent black, all four input channels are zero. Only the
            // alpha row's constant term (index 19) can make pixels visible
            // outside the source bounds.
            Self::ColorMatrix { coefficients } => coefficients[19] > 0.0,
            Self::Offset { .. } | Self::Blur { .. } | Self::DropShadow { .. } => false,
        }
    }

    /// Create a flood filter.
    #[inline]
    pub const fn flood(color: peniko::Color) -> Self {
        Self::Flood { color }
    }

    /// Create a uniform Gaussian blur filter.
    #[inline]
    pub const fn blur(sigma: f64) -> Self {
        Self::Blur {
            std_deviation_x: sigma,
            std_deviation_y: sigma,
            edge_mode: EdgeMode::None,
        }
    }

    /// Create a Gaussian blur filter with separate X/Y sigma values.
    #[inline]
    pub const fn blur_xy(std_deviation_x: f64, std_deviation_y: f64) -> Self {
        Self::Blur {
            std_deviation_x,
            std_deviation_y,
            edge_mode: EdgeMode::None,
        }
    }

    /// Create an offset/translation filter.
    #[inline]
    pub const fn offset(dx: f64, dy: f64) -> Self {
        Self::Offset { dx, dy }
    }

    /// Express this effect in destination coordinates using the transform's linear part.
    ///
    /// Returns `None` if the transformed blur kernel is not axis-aligned. A rotated
    /// anisotropic blur or a sheared blur can require a non-axis-aligned kernel.
    /// Backends with native affine filter support may apply those kernels directly instead.
    ///
    /// Inputs must pass [`crate::record::Scene::validate`] or
    /// [`crate::validation::ValidatingSink`] before conversion.
    #[must_use]
    pub fn in_device_space(self, transform: Affine) -> Option<Self> {
        let [a, b, c, d, ..] = transform.as_coeffs();
        let offset = |dx, dy| (a * dx + c * dy, b * dx + d * dy);
        let blur = |sx: f64, sy: f64| {
            // A quarter turn constructed with sin/cos has small residual coefficients.
            // Detect axis-preserving and axis-swapping transforms before normalizing
            // the rows. For a one-axis blur, normalizing a residual makes it unit length.
            let negligible = |value: f64, axis: f64| value.abs() <= f64::EPSILON * axis.abs();
            if negligible(b, a) && negligible(c, d) {
                return Some(((a * sx).abs(), (d * sy).abs()));
            }
            if negligible(a, b) && negligible(d, c) {
                return Some(((c * sy).abs(), (b * sx).abs()));
            }
            // Rows of A * diag(sx, sy). Their dot product is the off-diagonal
            // covariance; their lengths are the destination standard deviations.
            let x = Vec2::new(a * sx, c * sy);
            let y = Vec2::new(b * sx, d * sy);
            let (sx, sy) = (x.hypot(), y.hypot());
            // Allow cancellation error when a rotation leaves the covariance diagonal.
            if sx != 0.0 && sy != 0.0 && (x / sx).dot(y / sy).abs() > 32.0 * f64::EPSILON {
                return None;
            }
            Some((sx, sy))
        };
        Some(match self {
            Self::Flood { .. } | Self::ColorMatrix { .. } => self,
            Self::Offset { dx, dy } => {
                let (dx, dy) = offset(dx, dy);
                Self::Offset { dx, dy }
            }
            Self::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => {
                let (std_deviation_x, std_deviation_y) = blur(std_deviation_x, std_deviation_y)?;
                Self::Blur {
                    std_deviation_x,
                    std_deviation_y,
                    edge_mode,
                }
            }
            Self::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                color,
            } => {
                let (dx, dy) = offset(dx, dy);
                let (std_deviation_x, std_deviation_y) = blur(std_deviation_x, std_deviation_y)?;
                Self::DropShadow {
                    dx,
                    dy,
                    std_deviation_x,
                    std_deviation_y,
                    color,
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offsets_use_vectors_and_blurs_use_covariance() {
        let transform = Affine::new([0.0, 2.0, -3.0, 0.0, 100.0, 200.0]);
        assert_eq!(
            Filter::offset(4.0, 5.0).in_device_space(transform),
            Some(Filter::offset(-15.0, 8.0))
        );
        assert_eq!(
            Filter::blur_xy(4.0, 5.0).in_device_space(transform),
            Some(Filter::blur_xy(15.0, 8.0))
        );
        assert_eq!(
            Filter::blur(2.0).in_device_space(Affine::rotate(0.7)),
            Some(Filter::blur(2.0))
        );
        assert_eq!(
            Filter::blur_xy(2.0, 3.0).in_device_space(Affine::scale_non_uniform(-2.0, 0.0)),
            Some(Filter::blur_xy(4.0, 0.0))
        );
    }

    #[test]
    fn quarter_turns_map_one_axis_blurs_to_the_other_axis() {
        let blur = Filter::blur_xy(3.0, 0.0);
        let turn = Affine::rotate(core::f64::consts::FRAC_PI_2);
        assert_eq!(blur.in_device_space(turn), Some(Filter::blur_xy(0.0, 3.0)));
        assert_eq!(blur.in_device_space(turn * turn), Some(blur));
        assert_eq!(blur.in_device_space(Affine::rotate(0.1)), None);
    }

    #[test]
    fn shadow_transforms_offset_and_kernel() {
        let shadow = Filter::DropShadow {
            dx: 1.0,
            dy: 2.0,
            std_deviation_x: 3.0,
            std_deviation_y: 4.0,
            color: peniko::Color::BLACK,
        };
        assert_eq!(
            shadow.in_device_space(Affine::scale(2.0)),
            Some(Filter::DropShadow {
                dx: 2.0,
                dy: 4.0,
                std_deviation_x: 6.0,
                std_deviation_y: 8.0,
                color: peniko::Color::BLACK,
            })
        );
    }

    #[test]
    fn non_axis_aligned_kernels_are_not_representable() {
        assert_eq!(
            Filter::blur_xy(2.0, 1.0).in_device_space(Affine::rotate(0.7)),
            None
        );
        assert_eq!(
            Filter::blur(1.0).in_device_space(Affine::skew(0.5, 0.0)),
            None
        );
    }

    #[test]
    fn destination_parameters_keep_f64_range() {
        let large = f64::from(f32::MAX);
        assert_eq!(
            Filter::offset(large, 0.0).in_device_space(Affine::scale(2.0)),
            Some(Filter::offset(large * 2.0, 0.0))
        );
        assert_eq!(
            Filter::blur(large).in_device_space(Affine::scale(2.0)),
            Some(Filter::blur(large * 2.0))
        );
    }
}
