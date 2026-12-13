// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

//! tiny-skia backend for `imaging`.
//!
//! This crate provides a CPU renderer that consumes `imaging::record::Scene` values or streaming
//! `imaging::PaintSink` commands and produces RGBA8 image buffers using `tiny-skia`.
//!
//! The implementation was integrated from Floem's tiny-skia renderer and adapted to match the
//! public renderer shape used by the other `imaging_*` backends.
//!
//! The default `std` feature enables standard-library support. For an alloc-only build,
//! disable default features and enable `libm`.
//!
//! The default `std` feature enables foreground and backdrop filter graphs, evaluated
//! in filter-local coordinates. Backdrop graphs sample the immediate parent layer.
//! Graphs require transparent blur edges, matching zero or nonzero morphology
//! radii on both axes, and known input bounds for tiling.
//! Convolution with duplicate or wrap edges requires its output inside the input bounds.
//! Linear filter chains use destination coordinates. A chain that requires a rotated
//! anisotropic or sheared blur kernel returns [`Error::UnsupportedFilter`].
//!
//! Backdrop chains filter a copy of the immediate parent before the foreground is
//! composited. They support offsets, floods, blurs with transparent edges and drop
//! shadows on both `std` and `libm`. Unsupported kernels, edge modes and color
//! matrices return [`Error::UnsupportedBackdropFilter`].

#![deny(unsafe_code)]
#![no_std]
#![cfg_attr(not(test), warn(unused_crate_dependencies))]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

#[cfg(all(feature = "std", feature = "libm"))]
use hashbrown as _;
use imaging::{
    record::ValidateError,
    render::{ImageTargetError, RenderUnsupportedError},
};
#[cfg(feature = "std")]
use rustc_hash::FxHashMap;
#[cfg(not(feature = "std"))]
type FxHashMap<K, V> = hashbrown::HashMap<K, V, rustc_hash::FxBuildHasher>;
type Result<T, E = Error> = core::result::Result<T, E>;

/// Errors that can occur when rendering via tiny-skia.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The source failed shared paint validation.
    InvalidSource(ValidateError),
    /// The image target dimensions are invalid.
    Target(ImageTargetError),
    /// The caller-provided buffer format is not supported by this renderer.
    UnsupportedTargetFormat,
    /// The caller-provided buffer shape is not large enough for the target dimensions.
    InvalidTargetBuffer,
    /// This renderer cannot sample externally bound images.
    UnsupportedExternalImage,
    /// The filter graph or transformed filter kernel is unsupported.
    UnsupportedFilter,
    /// The tile exceeded the raster budget or its contents could not be rendered.
    Pattern(imaging::render::ImageRendererError),
    /// The requested backdrop filters cannot be rendered.
    UnsupportedBackdropFilter,
    /// An internal invariant was violated.
    Internal(&'static str),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::InvalidSource(err) => core::fmt::Display::fmt(err, f),
            Self::Target(err) => core::fmt::Display::fmt(err, f),
            Self::UnsupportedTargetFormat => {
                core::fmt::Display::fmt(&ImageTargetError::UnsupportedTargetFormat, f)
            }
            Self::InvalidTargetBuffer => {
                core::fmt::Display::fmt(&ImageTargetError::InvalidTargetBuffer, f)
            }
            Self::UnsupportedExternalImage => {
                core::fmt::Display::fmt(&RenderUnsupportedError::ExternalImage, f)
            }
            Self::Pattern(err) => write!(f, "cannot render pattern tile: {err}"),
            Self::UnsupportedFilter => core::fmt::Display::fmt(&RenderUnsupportedError::Filter, f),
            Self::UnsupportedBackdropFilter => {
                core::fmt::Display::fmt(&RenderUnsupportedError::BackdropFilter, f)
            }
            Self::Internal(message) => write!(f, "tiny-skia renderer error: {message}"),
        }
    }
}

impl core::error::Error for Error {
    fn source(&self) -> Option<&(dyn core::error::Error + 'static)> {
        match self {
            Self::InvalidSource(error) => Some(error),
            Self::Target(error) => Some(error),
            Self::Pattern(error) => Some(error),
            _ => None,
        }
    }
}

macro_rules! try_ret {
    ($e:expr) => {
        if let Some(e) = $e {
            e
        } else {
            return;
        }
    };
}

mod brushes;
mod composite;
#[cfg(feature = "std")]
mod filter_graph;
mod filters;
mod geometry;
mod images;
mod layers;
mod paint;
mod pixels;
mod renderer;
#[cfg(test)]
mod tests;
mod text;

pub use renderer::{
    CpuBufferAlphaMode, CpuBufferChannelOrder, CpuBufferFormat, CpuBufferTarget,
    CpuBufferTargetInfo, TinySkiaRender, TinySkiaRenderer,
};
