// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use skia_safe as sk;

use crate::Error;
use imaging::render::{ImageBufferFormat, ImageBufferTarget};

pub(super) fn supported_image_formats() -> Vec<ImageBufferFormat> {
    const CANDIDATE_FORMATS: &[ImageBufferFormat] = &[
        ImageBufferFormat::Rgba8Unorm,
        ImageBufferFormat::Rgba8UnormSrgb,
        ImageBufferFormat::Bgra8Unorm,
        ImageBufferFormat::Bgra8UnormSrgb,
        ImageBufferFormat::Rgb10a2Unorm,
        ImageBufferFormat::Rgba16Unorm,
        ImageBufferFormat::Rgba16Float,
    ];
    CANDIDATE_FORMATS
        .iter()
        .copied()
        .filter(|format| color_type_for_image_buffer_format(*format).is_ok())
        .collect()
}

fn image_target_width_bytes(width: u32, format: ImageBufferFormat) -> usize {
    usize::try_from(width)
        .expect("image width should fit in usize")
        .checked_mul(format.bytes_per_pixel())
        .expect("image row bytes should fit in usize")
}

fn color_type_for_image_buffer_format(format: ImageBufferFormat) -> Result<sk::ColorType, Error> {
    match format {
        // ImageInfo carries the sRGB color space. SRGBA8888 would apply
        // another transfer function when reading the surface into bytes.
        ImageBufferFormat::Rgba8Unorm | ImageBufferFormat::Rgba8UnormSrgb => {
            Ok(sk::ColorType::RGBA8888)
        }
        ImageBufferFormat::Bgra8Unorm | ImageBufferFormat::Bgra8UnormSrgb => {
            Ok(sk::ColorType::BGRA8888)
        }
        ImageBufferFormat::Rgb10a2Unorm => Ok(sk::ColorType::RGBA1010102),
        ImageBufferFormat::Rgba16Unorm => Ok(sk::ColorType::R16G16B16A16UNorm),
        ImageBufferFormat::Rgba16Float => Ok(sk::ColorType::RGBAF16),
    }
}

fn color_space_for_image_buffer_format(format: ImageBufferFormat) -> Option<sk::ColorSpace> {
    match format {
        ImageBufferFormat::Rgba8UnormSrgb | ImageBufferFormat::Bgra8UnormSrgb => {
            Some(sk::ColorSpace::new_srgb())
        }
        _ => None,
    }
}

#[cfg(feature = "gpu")]
pub(super) fn wgpu_texture_format_for_image_buffer_format(
    format: ImageBufferFormat,
) -> Result<wgpu::TextureFormat, Error> {
    match format {
        ImageBufferFormat::Rgba8Unorm => Ok(wgpu::TextureFormat::Rgba8Unorm),
        ImageBufferFormat::Rgba8UnormSrgb => Ok(wgpu::TextureFormat::Rgba8UnormSrgb),
        ImageBufferFormat::Bgra8Unorm => Ok(wgpu::TextureFormat::Bgra8Unorm),
        ImageBufferFormat::Bgra8UnormSrgb => Ok(wgpu::TextureFormat::Bgra8UnormSrgb),
        ImageBufferFormat::Rgb10a2Unorm => Ok(wgpu::TextureFormat::Rgb10a2Unorm),
        ImageBufferFormat::Rgba16Unorm => Ok(wgpu::TextureFormat::Rgba16Unorm),
        ImageBufferFormat::Rgba16Float => Ok(wgpu::TextureFormat::Rgba16Float),
    }
}

pub(super) fn read_surface_into_target(
    surface: &mut sk::Surface,
    target: ImageBufferTarget<'_>,
) -> Result<(), Error> {
    let snapshot = surface.image_snapshot();
    let width = u32::try_from(snapshot.width()).expect("positive skia width should fit in u32");
    let height = u32::try_from(snapshot.height()).expect("positive skia height should fit in u32");
    let width_bytes = image_target_width_bytes(width, target.format);
    if target.width != width || target.height != height {
        return Err(Error::Internal(
            "image target dimensions do not match renderer output",
        ));
    }
    if target.bytes_per_row < width_bytes {
        return Err(Error::Internal("image target row stride is too small"));
    }
    let required_len = target
        .bytes_per_row
        .checked_mul(usize::try_from(height).expect("image height should fit in usize"))
        .ok_or(Error::Target(
            imaging::render::ImageTargetError::InvalidTargetBuffer,
        ))?;
    if target.data.len() < required_len {
        return Err(Error::Internal("image target buffer is too small"));
    }
    let info = sk::ImageInfo::new(
        (
            i32::try_from(width).expect("image width should fit in i32"),
            i32::try_from(height).expect("image height should fit in i32"),
        ),
        color_type_for_image_buffer_format(target.format)?,
        sk::AlphaType::Unpremul,
        color_space_for_image_buffer_format(target.format),
    );
    if snapshot.read_pixels(
        &info,
        target.data,
        target.bytes_per_row,
        (0, 0),
        sk::image::CachingHint::Disallow,
    ) {
        Ok(())
    } else {
        Err(Error::Internal("read_pixels failed"))
    }
}

#[cfg(feature = "gpu")]
pub(super) fn color_type_for_wgpu_texture_format(
    texture_format: wgpu::TextureFormat,
) -> Result<sk::ColorType, Error> {
    match texture_format {
        wgpu::TextureFormat::Rgba8Unorm => Ok(sk::ColorType::RGBA8888),
        wgpu::TextureFormat::Rgba8UnormSrgb => Ok(sk::ColorType::SRGBA8888),
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => {
            Ok(sk::ColorType::BGRA8888)
        }
        wgpu::TextureFormat::Rgb10a2Unorm => Ok(sk::ColorType::RGBA1010102),
        wgpu::TextureFormat::Rgba16Unorm => Ok(sk::ColorType::R16G16B16A16UNorm),
        wgpu::TextureFormat::Rgba16Float => Ok(sk::ColorType::RGBAF16),
        _ => Err(Error::UnsupportedGpuTextureFormat),
    }
}

#[cfg(feature = "gpu")]
pub(super) fn color_space_for_wgpu_texture_format(
    texture_format: wgpu::TextureFormat,
) -> Option<sk::ColorSpace> {
    match texture_format {
        wgpu::TextureFormat::Rgba8UnormSrgb | wgpu::TextureFormat::Bgra8UnormSrgb => {
            Some(sk::ColorSpace::new_srgb())
        }
        _ => None,
    }
}
