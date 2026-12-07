// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::brushes::to_color;
use super::composite::{TinyBlendMode, draw_layer_pixmap};
use super::geometry::{
    f64_to_f32, floor_to_i32, rect_to_int_rect, round_to_i32, shape_to_path,
    translation_components_if_axis_aligned,
};
use super::layers::Layer;
use super::pixels::{LayerPixmap, LocalPixmapRegion, mul_div_255, usize_from_u32};
use super::renderer::{CacheColor, RendererCaches};
use crate::FxHashMap;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use imaging::{BlurredRoundedRect, Filter};
use kurbo::{Point, Rect};
use peniko::Color;
use peniko::kurbo::Size;
use tiny_skia::{
    FillRule, FilterQuality, IntRect, Paint, Pixmap, PixmapPaint, PremultipliedColorU8, Shader,
    Transform,
};

pub(super) type BlurredRRectCacheMap = FxHashMap<BlurredRRectCacheKey, (CacheColor, Arc<Pixmap>)>;
#[derive(Hash, PartialEq, Eq)]
pub(super) struct BlurredRRectCacheKey {
    x_bits: u64,
    y_bits: u64,
    width_bits: u64,
    height_bits: u64,
    radius_bits: u64,
    std_dev_bits: u64,
    color_rgba: u32,
}

fn blurred_rrect_cache_key(
    rect: Rect,
    radius: f64,
    std_dev: f64,
    color: Color,
) -> BlurredRRectCacheKey {
    BlurredRRectCacheKey {
        x_bits: rect.x0.to_bits(),
        y_bits: rect.y0.to_bits(),
        width_bits: rect.width().to_bits(),
        height_bits: rect.height().to_bits(),
        radius_bits: radius.to_bits(),
        std_dev_bits: std_dev.to_bits(),
        color_rgba: color.to_rgba8().to_u32(),
    }
}

fn render_blurred_rounded_rect_pixmap(
    rect: Rect,
    radius: f64,
    std_dev: f64,
    color: Color,
    width: u32,
    height: u32,
) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(width, height)?;
    let shape = rect.to_rounded_rect(radius);
    let path = shape_to_path(&shape)?;
    let paint = Paint {
        shader: Shader::SolidColor(to_color(color)),
        blend_mode: TinyBlendMode::SourceOver,
        anti_alias: true,
        ..Default::default()
    };
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    blur_pixmap(&pixmap, f64_to_f32(std_dev), f64_to_f32(std_dev))
}

pub(super) fn render_cached_blurred_rounded_rect(
    caches: &mut RendererCaches,
    cache_color: CacheColor,
    layer: &mut Layer<'_>,
    draw: &BlurredRoundedRect,
    blend_mode: TinyBlendMode,
) -> bool {
    let Some((dx, dy)) = translation_components_if_axis_aligned(draw.transform) else {
        return false;
    };
    let translated_rect = translate_rect(draw.rect, dx, dy);
    let Some(bounds) = rect_to_int_rect(blur_bounds(translated_rect, draw.std_dev, draw.std_dev))
    else {
        return false;
    };
    let local_rect = translate_rect(
        translated_rect,
        -f64::from(bounds.x()),
        -f64::from(bounds.y()),
    );
    let key = blurred_rrect_cache_key(local_rect, draw.radius, draw.std_dev, draw.color);
    let pixmap = if let Some((entry_color, pixmap)) = caches.blurred_rrect_cache.get_mut(&key) {
        *entry_color = cache_color;
        pixmap.clone()
    } else {
        let Some(pixmap) = render_blurred_rounded_rect_pixmap(
            local_rect,
            draw.radius,
            draw.std_dev,
            draw.color,
            bounds.width(),
            bounds.height(),
        ) else {
            return false;
        };
        let pixmap = Arc::new(pixmap);
        caches
            .blurred_rrect_cache
            .insert(key, (cache_color, pixmap.clone()));
        pixmap
    };

    let x = bounds.x() - round_to_i32(layer.origin.x);
    let y = bounds.y() - round_to_i32(layer.origin.y);
    draw_layer_pixmap(
        pixmap.as_ref(),
        x,
        y,
        layer,
        blend_mode,
        draw.composite.alpha.clamp(0.0, 1.0),
        true,
    );
    true
}

pub(super) fn gaussian_box_radii(sigma: f32) -> Option<[i32; 3]> {
    if !sigma.is_finite() || sigma <= 0.0 {
        return None;
    }

    let n = 3.0_f64;
    let sigma = f64::from(sigma);
    let ideal_width = ((12.0 * sigma * sigma / n) + 1.0).sqrt();
    if ideal_width > f64::from(i32::MAX - 2) {
        return None;
    }
    let mut lower_width = floor_to_i32(ideal_width);
    if lower_width % 2 == 0 {
        lower_width -= 1;
    }
    let upper_width = lower_width + 2;
    let m_ideal = (12.0 * sigma * sigma
        - n * f64::from(lower_width).powi(2)
        - 4.0 * n * f64::from(lower_width)
        - 3.0 * n)
        / (-4.0 * f64::from(lower_width) - 4.0);
    let lower_count = usize::try_from(round_to_i32(m_ideal.clamp(0.0, n)))
        .expect("box blur lower count must fit usize");

    let mut radii = [0_i32; 3];
    for (i, radius) in radii.iter_mut().enumerate() {
        let width = if i < lower_count {
            lower_width
        } else {
            upper_width
        };
        *radius = (width - 1) / 2;
    }
    Some(radii)
}

fn box_blur_pass(
    src: &[PremultipliedColorU8],
    width: usize,
    height: usize,
    radius: i32,
    horizontal: bool,
) -> Vec<PremultipliedColorU8> {
    if radius <= 0 {
        return src.to_vec();
    }

    let mut dst = vec![
        PremultipliedColorU8::from_rgba(0, 0, 0, 0)
            .expect("transparent premultiplied color is valid");
        src.len()
    ];
    let window = u32::try_from(radius * 2 + 1).expect("window fits u32");
    let width_i32 = i32::try_from(width).expect("width fits i32");
    let height_i32 = i32::try_from(height).expect("height fits i32");

    if horizontal {
        for y in 0..height {
            let row = y * width;
            let mut sum_r = 0_u32;
            let mut sum_g = 0_u32;
            let mut sum_b = 0_u32;
            let mut sum_a = 0_u32;

            for sample_x in 0..=radius.min(width_i32 - 1) {
                let px = src[row + usize::try_from(sample_x).expect("sample_x fits usize")];
                sum_r += u32::from(px.red());
                sum_g += u32::from(px.green());
                sum_b += u32::from(px.blue());
                sum_a += u32::from(px.alpha());
            }

            for x in 0..width {
                let idx = row + x;
                dst[idx] = average_premultiplied_channels(sum_r, sum_g, sum_b, sum_a, window);

                let x_i32 = i32::try_from(x).expect("x fits i32");
                let remove_x = x_i32 - radius;
                if remove_x >= 0 {
                    let px = src[row + usize::try_from(remove_x).expect("remove_x fits usize")];
                    sum_r -= u32::from(px.red());
                    sum_g -= u32::from(px.green());
                    sum_b -= u32::from(px.blue());
                    sum_a -= u32::from(px.alpha());
                }

                let add_x = x_i32 + radius + 1;
                if add_x < width_i32 {
                    let px = src[row + usize::try_from(add_x).expect("add_x fits usize")];
                    sum_r += u32::from(px.red());
                    sum_g += u32::from(px.green());
                    sum_b += u32::from(px.blue());
                    sum_a += u32::from(px.alpha());
                }
            }
        }
    } else {
        for x in 0..width {
            let mut sum_r = 0_u32;
            let mut sum_g = 0_u32;
            let mut sum_b = 0_u32;
            let mut sum_a = 0_u32;

            for sample_y in 0..=radius.min(height_i32 - 1) {
                let px = src[usize::try_from(sample_y).expect("sample_y fits usize") * width + x];
                sum_r += u32::from(px.red());
                sum_g += u32::from(px.green());
                sum_b += u32::from(px.blue());
                sum_a += u32::from(px.alpha());
            }

            for y in 0..height {
                let idx = y * width + x;
                dst[idx] = average_premultiplied_channels(sum_r, sum_g, sum_b, sum_a, window);

                let y_i32 = i32::try_from(y).expect("y fits i32");
                let remove_y = y_i32 - radius;
                if remove_y >= 0 {
                    let px =
                        src[usize::try_from(remove_y).expect("remove_y fits usize") * width + x];
                    sum_r -= u32::from(px.red());
                    sum_g -= u32::from(px.green());
                    sum_b -= u32::from(px.blue());
                    sum_a -= u32::from(px.alpha());
                }

                let add_y = y_i32 + radius + 1;
                if add_y < height_i32 {
                    let px = src[usize::try_from(add_y).expect("add_y fits usize") * width + x];
                    sum_r += u32::from(px.red());
                    sum_g += u32::from(px.green());
                    sum_b += u32::from(px.blue());
                    sum_a += u32::from(px.alpha());
                }
            }
        }
    }

    dst
}

fn average_premultiplied_channels(
    sum_r: u32,
    sum_g: u32,
    sum_b: u32,
    sum_a: u32,
    window: u32,
) -> PremultipliedColorU8 {
    PremultipliedColorU8::from_rgba(
        u8::try_from((sum_r + window / 2) / window).expect("r fits u8"),
        u8::try_from((sum_g + window / 2) / window).expect("g fits u8"),
        u8::try_from((sum_b + window / 2) / window).expect("b fits u8"),
        u8::try_from((sum_a + window / 2) / window).expect("a fits u8"),
    )
    .expect("box blur of premultiplied colors must remain premultiplied")
}

pub(super) fn blur_pixmap(pixmap: &Pixmap, sigma_x: f32, sigma_y: f32) -> Option<Pixmap> {
    let width = usize_from_u32(pixmap.width());
    let height = usize_from_u32(pixmap.height());
    let mut current = pixmap.pixels().to_vec();

    if let Some(radii_x) = gaussian_box_radii(sigma_x) {
        for radius in radii_x {
            current = box_blur_pass(&current, width, height, radius, true);
        }
    }
    if let Some(radii_y) = gaussian_box_radii(sigma_y) {
        for radius in radii_y {
            current = box_blur_pass(&current, width, height, radius, false);
        }
    }

    let mut blurred = Pixmap::new(pixmap.width(), pixmap.height())?;
    blurred.pixels_mut().copy_from_slice(&current);
    Some(blurred)
}

fn offset_pixmap(pixmap: &Pixmap, dx: i32, dy: i32) -> Option<Pixmap> {
    let mut shifted = Pixmap::new(pixmap.width(), pixmap.height())?;
    shifted.draw_pixmap(
        dx,
        dy,
        pixmap.as_ref(),
        &PixmapPaint {
            opacity: 1.0,
            blend_mode: TinyBlendMode::SourceOver,
            quality: FilterQuality::Nearest,
        },
        Transform::identity(),
        None,
    );
    Some(shifted)
}

fn drop_shadow_pixmap(
    pixmap: &Pixmap,
    dx: i32,
    dy: i32,
    sigma_x: f32,
    sigma_y: f32,
    color: Color,
) -> Option<Pixmap> {
    let mut shadow = Pixmap::new(pixmap.width(), pixmap.height())?;
    let tint = color.to_rgba8();
    for (src, dst) in pixmap.pixels().iter().zip(shadow.pixels_mut()) {
        let alpha = mul_div_255(src.alpha(), tint.a);
        *dst = tiny_skia::Color::from_rgba8(tint.r, tint.g, tint.b, alpha)
            .premultiply()
            .to_color_u8();
    }

    let blurred = blur_pixmap(&shadow, sigma_x, sigma_y)?;
    let mut combined = offset_pixmap(&blurred, dx, dy)?;
    combined.draw_pixmap(
        0,
        0,
        pixmap.as_ref(),
        &PixmapPaint {
            opacity: 1.0,
            blend_mode: TinyBlendMode::SourceOver,
            quality: FilterQuality::Nearest,
        },
        Transform::identity(),
        None,
    );
    Some(combined)
}

pub(super) fn translate_rect(rect: Rect, dx: f64, dy: f64) -> Rect {
    Rect::new(rect.x0 + dx, rect.y0 + dy, rect.x1 + dx, rect.y1 + dy)
}

fn blur_bounds(rect: Rect, sigma_x: f64, sigma_y: f64) -> Rect {
    let pad_x = (sigma_x * 3.0).ceil();
    let pad_y = (sigma_y * 3.0).ceil();
    Rect::new(
        rect.x0 - pad_x,
        rect.y0 - pad_y,
        rect.x1 + pad_x,
        rect.y1 + pad_y,
    )
}

fn pixmap_region_bounds(pixmap: &Pixmap, rect: Rect) -> Option<IntRect> {
    let bounds = rect.intersect(Rect::from_origin_size(
        Point::ZERO,
        Size::new(f64::from(pixmap.width()), f64::from(pixmap.height())),
    ));
    rect_to_int_rect(bounds)
}

fn blur_pixmap_local(
    pixmap: &Pixmap,
    bounds: Option<Rect>,
    sigma_x: f32,
    sigma_y: f32,
) -> Option<Pixmap> {
    let Some(bounds) = bounds else {
        return blur_pixmap(pixmap, sigma_x, sigma_y);
    };
    let region = pixmap_region_bounds(
        pixmap,
        blur_bounds(bounds, f64::from(sigma_x), f64::from(sigma_y)),
    )?;
    let mut local = LocalPixmapRegion::extract(pixmap.as_ref(), region)?;
    local.pixmap = blur_pixmap(&local.pixmap, sigma_x, sigma_y)?;
    local.place_into_full_size(pixmap.width(), pixmap.height())
}

fn drop_shadow_pixmap_local(
    pixmap: &Pixmap,
    bounds: Option<Rect>,
    dx: i32,
    dy: i32,
    sigma_x: f32,
    sigma_y: f32,
    color: Color,
) -> Option<Pixmap> {
    let Some(bounds) = bounds else {
        return drop_shadow_pixmap(pixmap, dx, dy, sigma_x, sigma_y, color);
    };

    let padded = blur_bounds(bounds, f64::from(sigma_x), f64::from(sigma_y));
    let shadow_bounds = translate_rect(padded, f64::from(dx), f64::from(dy));
    let region = pixmap_region_bounds(pixmap, bounds.union(shadow_bounds))?;
    let mut local = LocalPixmapRegion::extract(pixmap.as_ref(), region)?;
    local.pixmap = drop_shadow_pixmap(&local.pixmap, dx, dy, sigma_x, sigma_y, color)?;
    local.place_into_full_size(pixmap.width(), pixmap.height())
}

fn filter_output_bounds(bounds: Option<Rect>, filter: &Filter, pixmap: &Pixmap) -> Option<Rect> {
    match *filter {
        Filter::Flood { .. } => Some(Rect::from_origin_size(
            Point::ZERO,
            Size::new(f64::from(pixmap.width()), f64::from(pixmap.height())),
        )),
        Filter::Blur {
            std_deviation_x,
            std_deviation_y,
            ..
        } => bounds.map(|rect| blur_bounds(rect, std_deviation_x, std_deviation_y)),
        Filter::ColorMatrix { .. } => bounds,
        Filter::Offset { dx, dy } => {
            let dx = f64::from(round_to_i32(dx));
            let dy = f64::from(round_to_i32(dy));
            bounds.map(|rect| translate_rect(rect, dx, dy))
        }
        Filter::DropShadow {
            dx,
            dy,
            std_deviation_x,
            std_deviation_y,
            ..
        } => {
            let dx = f64::from(round_to_i32(dx));
            let dy = f64::from(round_to_i32(dy));
            bounds.map(|rect| {
                let shadow =
                    translate_rect(blur_bounds(rect, std_deviation_x, std_deviation_y), dx, dy);
                rect.union(shadow)
            })
        }
    }
}

fn filter_pixmap(pixmap: &Pixmap, bounds: Option<Rect>, filter: &Filter) -> Option<Pixmap> {
    match *filter {
        Filter::Flood { color } => {
            let mut flooded = Pixmap::new(pixmap.width(), pixmap.height())?;
            flooded.fill(to_color(color));
            Some(flooded)
        }
        Filter::Blur {
            std_deviation_x,
            std_deviation_y,
            edge_mode: imaging::filter::EdgeMode::None,
        } => blur_pixmap_local(
            pixmap,
            bounds,
            f64_to_f32(std_deviation_x),
            f64_to_f32(std_deviation_y),
        ),
        Filter::DropShadow {
            dx,
            dy,
            std_deviation_x,
            std_deviation_y,
            color,
        } => drop_shadow_pixmap_local(
            pixmap,
            bounds,
            round_to_i32(dx),
            round_to_i32(dy),
            f64_to_f32(std_deviation_x),
            f64_to_f32(std_deviation_y),
            color,
        ),
        Filter::Offset { dx, dy } => offset_pixmap(pixmap, round_to_i32(dx), round_to_i32(dy)),
        Filter::Blur { .. } | Filter::ColorMatrix { .. } => None,
    }
}

pub(super) fn apply_group_filters(layer: &mut Layer<'_>) {
    if layer.filters.is_empty() {
        return;
    }
    let Some(pixmap) = (match &layer.pixmap {
        LayerPixmap::Owned(pixmap) => Some(pixmap.clone()),
        LayerPixmap::Borrowed(_) => None,
    }) else {
        return;
    };

    let mut current = pixmap;
    let mut bounds = layer.draw_bounds;
    for filter in &layer.filters {
        let Some(next) = filter_pixmap(&current, bounds, filter) else {
            continue;
        };
        bounds = filter_output_bounds(bounds, filter, &current);
        current = next;
    }

    if let LayerPixmap::Owned(pixmap) = &mut layer.pixmap {
        *pixmap = current;
    }
    layer.draw_bounds = bounds;
}
