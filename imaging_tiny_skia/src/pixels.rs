// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use tiny_skia::Stroke as TinyStroke;
use tiny_skia::{
    FillRule, IntRect, Mask, Paint, Path, Pixmap, PixmapMut, PixmapPaint, PixmapRef,
    PremultipliedColorU8, Transform,
};

pub(super) enum LayerPixmap<'a> {
    Owned(Pixmap),
    Borrowed(PixmapMut<'a>),
}

impl LayerPixmap<'_> {
    pub(super) fn as_ref(&self) -> PixmapRef<'_> {
        match self {
            Self::Owned(pixmap) => pixmap.as_ref(),
            Self::Borrowed(pixmap) => pixmap.as_ref(),
        }
    }

    pub(super) fn width(&self) -> u32 {
        match self {
            Self::Owned(pixmap) => pixmap.width(),
            Self::Borrowed(pixmap) => pixmap.width(),
        }
    }

    pub(super) fn height(&self) -> u32 {
        match self {
            Self::Owned(pixmap) => pixmap.height(),
            Self::Borrowed(pixmap) => pixmap.height(),
        }
    }

    pub(super) fn fill(&mut self, color: tiny_skia::Color) {
        match self {
            Self::Owned(pixmap) => pixmap.fill(color),
            Self::Borrowed(pixmap) => pixmap.fill(color),
        }
    }

    pub(super) fn pixels_mut(&mut self) -> &mut [PremultipliedColorU8] {
        match self {
            Self::Owned(pixmap) => pixmap.pixels_mut(),
            Self::Borrowed(pixmap) => pixmap.pixels_mut(),
        }
    }

    pub(super) fn data(&self) -> &[u8] {
        match self {
            Self::Owned(pixmap) => pixmap.data(),
            Self::Borrowed(pixmap) => pixmap.as_ref().data(),
        }
    }

    pub(super) fn data_mut(&mut self) -> &mut [u8] {
        match self {
            Self::Owned(pixmap) => pixmap.data_mut(),
            Self::Borrowed(pixmap) => pixmap.data_mut(),
        }
    }

    pub(super) fn fill_rect(
        &mut self,
        rect: tiny_skia::Rect,
        paint: &Paint<'_>,
        transform: Transform,
        mask: Option<&Mask>,
    ) {
        match self {
            Self::Owned(pixmap) => pixmap.fill_rect(rect, paint, transform, mask),
            Self::Borrowed(pixmap) => pixmap.fill_rect(rect, paint, transform, mask),
        }
    }

    pub(super) fn fill_path(
        &mut self,
        path: &Path,
        paint: &Paint<'_>,
        fill_rule: FillRule,
        transform: Transform,
        mask: Option<&Mask>,
    ) {
        match self {
            Self::Owned(pixmap) => pixmap.fill_path(path, paint, fill_rule, transform, mask),
            Self::Borrowed(pixmap) => pixmap.fill_path(path, paint, fill_rule, transform, mask),
        }
    }

    pub(super) fn stroke_path(
        &mut self,
        path: &Path,
        paint: &Paint<'_>,
        stroke: &TinyStroke,
        transform: Transform,
        mask: Option<&Mask>,
    ) {
        match self {
            Self::Owned(pixmap) => pixmap.stroke_path(path, paint, stroke, transform, mask),
            Self::Borrowed(pixmap) => pixmap.stroke_path(path, paint, stroke, transform, mask),
        }
    }

    pub(super) fn draw_pixmap(
        &mut self,
        x: i32,
        y: i32,
        pixmap: PixmapRef<'_>,
        paint: &PixmapPaint,
        transform: Transform,
        mask: Option<&Mask>,
    ) {
        match self {
            Self::Owned(dst) => dst.draw_pixmap(x, y, pixmap, paint, transform, mask),
            Self::Borrowed(dst) => dst.draw_pixmap(x, y, pixmap, paint, transform, mask),
        }
    }

    pub(super) fn clone_rect(&self, rect: IntRect) -> Option<Pixmap> {
        match self {
            Self::Owned(pixmap) => pixmap.clone_rect(rect),
            Self::Borrowed(pixmap) => pixmap.as_ref().clone_rect(rect),
        }
    }
}

pub(super) fn usize_from_u32(value: u32) -> usize {
    usize::try_from(value).expect("u32 value must fit in usize")
}

pub(super) fn mul_div_255(value: u8, factor: u8) -> u8 {
    u8::try_from((u16::from(value) * u16::from(factor) + 127) / 255)
        .expect("scaled 8-bit value must fit in u8")
}

const PACKED_RB_MASK: u32 = 0x00ff_00ff;
const PACKED_BIAS: u32 = 0x0080_0080;

#[cfg(target_endian = "little")]
const PACKED_ALPHA_SHIFT: u32 = 24;

#[cfg(target_endian = "big")]
const PACKED_ALPHA_SHIFT: u32 = 0;

#[inline(always)]
fn mul_div_255_packed(packed: u32, factor: u32) -> u32 {
    let product = packed.wrapping_mul(factor).wrapping_add(PACKED_BIAS);
    product
        .wrapping_add((product >> 8) & PACKED_RB_MASK)
        .wrapping_shr(8)
        & PACKED_RB_MASK
}

#[inline(always)]
fn scale_packed_premultiplied_color(pixel: u32, alpha: u32) -> u32 {
    let rb = mul_div_255_packed(pixel & PACKED_RB_MASK, alpha);
    let ga = mul_div_255_packed((pixel >> 8) & PACKED_RB_MASK, alpha) << 8;
    rb | ga
}

#[inline(always)]
fn blend_source_over_packed(src: u32, dst: u32) -> u32 {
    let src_alpha = src >> PACKED_ALPHA_SHIFT;
    if src_alpha == 255 {
        return src;
    }
    if src_alpha == 0 {
        return dst;
    }

    src.wrapping_add(scale_packed_premultiplied_color(dst, 255 - src_alpha))
}

pub(super) fn scale_premultiplied_color(
    color: PremultipliedColorU8,
    alpha: u8,
) -> PremultipliedColorU8 {
    if alpha == 255 {
        return color;
    }

    PremultipliedColorU8::from_rgba(
        mul_div_255(color.red(), alpha),
        mul_div_255(color.green(), alpha),
        mul_div_255(color.blue(), alpha),
        mul_div_255(color.alpha(), alpha),
    )
    .expect("scaled premultiplied color must remain premultiplied")
}

#[inline(always)]
pub(super) fn blit_pixmap_source_over_unmasked(
    src_pixels: &[PremultipliedColorU8],
    dst_pixels: &mut [PremultipliedColorU8],
    src_width: usize,
    dst_width: usize,
    draw_x: i32,
    draw_y: i32,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> bool {
    let src_pixels = bytemuck::cast_slice::<PremultipliedColorU8, u32>(src_pixels);
    let dst_pixels = bytemuck::cast_slice_mut::<PremultipliedColorU8, u32>(dst_pixels);
    let row_len = x1 - x0;
    let src_x0 = match usize::try_from(match i32::try_from(x0) {
        Ok(value) => value.saturating_sub(draw_x),
        Err(_) => return false,
    }) {
        Ok(value) => value,
        Err(_) => return false,
    };
    for dst_y in y0..y1 {
        let dst_y_i32 = match i32::try_from(dst_y) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let src_y = match usize::try_from(dst_y_i32.saturating_sub(draw_y)) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let src_row_start = src_y * src_width + src_x0;
        let dst_row_start = dst_y * dst_width + x0;
        let src_row = &src_pixels[src_row_start..src_row_start + row_len];
        let dst_row = &mut dst_pixels[dst_row_start..dst_row_start + row_len];

        for i in 0..row_len {
            let src = src_row[i];
            let src_alpha = src >> PACKED_ALPHA_SHIFT;
            if src_alpha == 0 {
                continue;
            }
            if src_alpha == 255 {
                dst_row[i] = src;
                continue;
            }
            dst_row[i] = blend_source_over_packed(src, dst_row[i]);
        }
    }

    true
}

#[inline(always)]
pub(super) fn blit_pixmap_source_over_masked(
    src_pixels: &[PremultipliedColorU8],
    dst_pixels: &mut [PremultipliedColorU8],
    mask: &[u8],
    src_width: usize,
    dst_width: usize,
    mask_width: usize,
    draw_x: i32,
    draw_y: i32,
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
) -> bool {
    let src_pixels = bytemuck::cast_slice::<PremultipliedColorU8, u32>(src_pixels);
    let dst_pixels = bytemuck::cast_slice_mut::<PremultipliedColorU8, u32>(dst_pixels);
    let row_len = x1 - x0;
    let src_x0 = match usize::try_from(match i32::try_from(x0) {
        Ok(value) => value.saturating_sub(draw_x),
        Err(_) => return false,
    }) {
        Ok(value) => value,
        Err(_) => return false,
    };
    for dst_y in y0..y1 {
        let dst_y_i32 = match i32::try_from(dst_y) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let src_y = match usize::try_from(dst_y_i32.saturating_sub(draw_y)) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let src_row_start = src_y * src_width + src_x0;
        let dst_row_start = dst_y * dst_width + x0;
        let mask_row_start = dst_y * mask_width + x0;
        let src_row = &src_pixels[src_row_start..src_row_start + row_len];
        let dst_row = &mut dst_pixels[dst_row_start..dst_row_start + row_len];
        let mask_row = &mask[mask_row_start..mask_row_start + row_len];

        for i in 0..row_len {
            let coverage = mask_row[i];
            let src = src_row[i];
            if coverage == 0 || (src >> PACKED_ALPHA_SHIFT) == 0 {
                continue;
            }

            let src = scale_packed_premultiplied_color(src, u32::from(coverage));
            if (src >> PACKED_ALPHA_SHIFT) == 255 {
                dst_row[i] = src;
                continue;
            }
            dst_row[i] = blend_source_over_packed(src, dst_row[i]);
        }
    }

    true
}

pub(super) fn unpremultiply_channel(channel: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    if alpha == u8::MAX {
        return channel;
    }

    let value = (u32::from(channel) * 255 + u32::from(alpha) / 2) / u32::from(alpha);
    u8::try_from(value.min(u32::from(u8::MAX))).expect("unpremultiplied channel must fit in u8")
}

pub(super) struct LocalPixmapRegion {
    pub(super) bounds: IntRect,
    pub(super) pixmap: Pixmap,
}

impl LocalPixmapRegion {
    pub(super) fn extract(pixmap: PixmapRef<'_>, bounds: IntRect) -> Option<Self> {
        Some(Self {
            bounds,
            pixmap: pixmap.clone_rect(bounds)?,
        })
    }

    pub(super) fn place_into_full_size(
        self,
        target_width: u32,
        target_height: u32,
    ) -> Option<Pixmap> {
        let mut output = Pixmap::new(target_width, target_height)?;
        let origin_x = usize::try_from(self.bounds.x()).expect("origin_x fits usize");
        let origin_y = usize::try_from(self.bounds.y()).expect("origin_y fits usize");
        let target_stride = usize_from_u32(target_width) * 4;
        let local_stride = usize_from_u32(self.pixmap.width()) * 4;
        let local_height = usize_from_u32(self.pixmap.height());
        let src = self.pixmap.data();
        let dst = output.data_mut();

        for row in 0..local_height {
            let src_start = row * local_stride;
            let src_end = src_start + local_stride;
            let dst_start = (origin_y + row) * target_stride + origin_x * 4;
            let dst_end = dst_start + local_stride;
            dst[dst_start..dst_end].copy_from_slice(&src[src_start..src_end]);
        }
        Some(output)
    }
}
