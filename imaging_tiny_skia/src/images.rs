// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use kurbo::Stroke as KurboStroke;

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::brushes::{opacity_to_u8, to_spread_mode};
use super::composite::TinyBlendMode;
use super::filters::translate_rect;
use super::geometry::{
    affine_to_skia, f32_to_i32, f64_to_f32, integer_translation, kurbo_stroke_to_tiny_stroke,
    nearly_integral, rect_to_int_rect, shape_to_path, to_skia_rect,
};
use super::layers::Layer;
use super::pixels::{
    blit_pixmap_source_over_masked, blit_pixmap_source_over_unmasked, mul_div_255,
    scale_premultiplied_color, usize_from_u32,
};
use super::renderer::{CacheColor, RendererCaches};
use crate::FxHashMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::borrow::Borrow;
use core::mem::{Discriminant, discriminant};
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use kurbo::{Affine, Point, Rect, Shape, Vec2};
use peniko::{Extend, ImageData, ImageQuality};
use tiny_skia::{
    FillRule, FilterQuality, Mask, Paint, Pattern, Pixmap, PixmapPaint, PremultipliedColorU8,
    SpreadMode, Transform,
};

pub(super) type ImageCacheMap = FxHashMap<ImageCacheKey, (CacheColor, Arc<Pixmap>)>;
pub(super) type ScaledImageCacheMap = FxHashMap<ScaledImageCacheKey, (CacheColor, Arc<Pixmap>)>;
#[derive(Hash, PartialEq, Eq)]
pub(super) struct ImageCacheKey {
    blob: u64,
    width: u32,
    height: u32,
    format: Discriminant<peniko::ImageFormat>,
    alpha_type: Discriminant<peniko::ImageAlphaType>,
}
impl ImageCacheKey {
    fn new(image: &ImageData) -> Self {
        Self {
            blob: image.data.id(),
            width: image.width,
            height: image.height,
            format: discriminant(&image.format),
            alpha_type: discriminant(&image.alpha_type),
        }
    }
}

#[derive(Hash, PartialEq, Eq)]
pub(super) struct ScaledImageCacheKey {
    image: ImageCacheKey,
    width: u32,
    height: u32,
    quality: Discriminant<ImageQuality>,
}

impl Layer<'_> {
    pub(super) fn try_draw_pixmap_translate_only(
        &mut self,
        pixmap: &Pixmap,
        x: f64,
        y: f64,
        transform: Affine,
        quality: FilterQuality,
    ) -> bool {
        let Some((draw_x, draw_y)) = integer_translation(transform, x, y) else {
            return false;
        };

        let rect = Rect::from_origin_size(
            (f64::from(draw_x), f64::from(draw_y)),
            (f64::from(pixmap.width()), f64::from(pixmap.height())),
        );
        if !self.intersects_clip(rect, Affine::IDENTITY) {
            return true;
        }

        self.mark_drawn_rect_inflated(
            translate_rect(rect, self.origin.x, self.origin.y),
            Affine::IDENTITY,
            2.0,
        );
        if quality == FilterQuality::Nearest && self.blit_pixmap_source_over(pixmap, draw_x, draw_y)
        {
            return true;
        }

        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality,
        };
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        self.pixmap.draw_pixmap(
            draw_x,
            draw_y,
            pixmap.as_ref(),
            &paint,
            Transform::identity(),
            clip_mask,
        );
        true
    }

    pub(super) fn blit_pixmap_source_over(
        &mut self,
        pixmap: &Pixmap,
        draw_x: i32,
        draw_y: i32,
    ) -> bool {
        let Some((x0, y0, x1, y1)) = self.blit_bounds(pixmap, draw_x, draw_y) else {
            return true;
        };

        let src_width = match usize::try_from(pixmap.width()) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let dst_width = match usize::try_from(self.pixmap.width()) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let src_pixels = pixmap.pixels();
        let dst_pixels = self.pixmap.pixels_mut();

        let x0 = match usize::try_from(x0) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let y0 = match usize::try_from(y0) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let x1 = match usize::try_from(x1) {
            Ok(value) => value,
            Err(_) => return false,
        };
        let y1 = match usize::try_from(y1) {
            Ok(value) => value,
            Err(_) => return false,
        };

        if self.clip.is_some() && self.simple_clip.is_none() {
            let mask_width = match usize::try_from(self.mask.width()) {
                Ok(value) => value,
                Err(_) => return false,
            };
            let mask = self.mask.data();
            return blit_pixmap_source_over_masked(
                src_pixels, dst_pixels, mask, src_width, dst_width, mask_width, draw_x, draw_y, x0,
                y0, x1, y1,
            );
        }

        blit_pixmap_source_over_unmasked(
            src_pixels, dst_pixels, src_width, dst_width, draw_x, draw_y, x0, y0, x1, y1,
        )
    }

    fn blit_bounds(
        &self,
        pixmap: &Pixmap,
        draw_x: i32,
        draw_y: i32,
    ) -> Option<(i32, i32, i32, i32)> {
        let mut x0 = draw_x.max(0);
        let mut y0 = draw_y.max(0);
        let pixmap_width = i32::try_from(pixmap.width()).ok()?;
        let pixmap_height = i32::try_from(pixmap.height()).ok()?;
        let target_width = i32::try_from(self.pixmap.width()).ok()?;
        let target_height = i32::try_from(self.pixmap.height()).ok()?;
        let mut x1 = draw_x.saturating_add(pixmap_width).min(target_width);
        let mut y1 = draw_y.saturating_add(pixmap_height).min(target_height);

        if let Some(simple_clip) = self.simple_clip {
            let clip_rect = rect_to_int_rect(simple_clip)?;
            x0 = x0.max(clip_rect.x());
            y0 = y0.max(clip_rect.y());
            x1 = x1.min(clip_rect.x() + i32::try_from(clip_rect.width()).ok()?);
            y1 = y1.min(clip_rect.y() + i32::try_from(clip_rect.height()).ok()?);
        }

        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    pub(super) fn render_pixmap_direct(
        &mut self,
        img_pixmap: &Pixmap,
        x: f32,
        y: f32,
        transform: Affine,
        quality: FilterQuality,
    ) {
        let device_transform = Affine::translate((-self.origin.x, -self.origin.y)) * transform;
        if self.try_draw_pixmap_translate_only(
            img_pixmap,
            x as f64,
            y as f64,
            device_transform,
            quality,
        ) {
            return;
        }

        let img_rect = Rect::from_origin_size(
            (x, y),
            (img_pixmap.width() as f64, img_pixmap.height() as f64),
        );
        if !self.intersects_clip(img_rect, device_transform) {
            return;
        }
        self.mark_drawn_rect_inflated(img_rect, transform, 2.0);
        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: tiny_skia::BlendMode::SourceOver,
            quality,
        };
        let transform = affine_to_skia(device_transform * Affine::translate((x as f64, y as f64)));
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        self.pixmap
            .draw_pixmap(0, 0, img_pixmap.as_ref(), &paint, transform, clip_mask);
    }

    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "This helper is exercised by tests and kept for future fast paths"
        )
    )]
    pub(super) fn render_pixmap_rect(
        &mut self,
        pixmap: &Pixmap,
        rect: Rect,
        transform: Affine,
        quality: ImageQuality,
    ) {
        self.draw_pixmap_rect(
            pixmap,
            rect,
            transform,
            PixmapPaint {
                opacity: 1.0,
                blend_mode: tiny_skia::BlendMode::SourceOver,
                quality: image_quality_to_filter_quality(quality),
            },
        );
    }

    pub(super) fn draw_pixmap_rect(
        &mut self,
        pixmap: &Pixmap,
        rect: Rect,
        transform: Affine,
        paint: PixmapPaint,
    ) {
        let local_transform = Affine::translate((rect.x0, rect.y0)).then_scale_non_uniform(
            rect.width() / pixmap.width() as f64,
            rect.height() / pixmap.height() as f64,
        );
        let composite_transform = transform * local_transform;

        // The translation fast path always draws fully opaque source-over.
        if paint.opacity == 1.0
            && paint.blend_mode == TinyBlendMode::SourceOver
            && self.try_draw_pixmap_translate_only(
                pixmap,
                0.0,
                0.0,
                composite_transform,
                paint.quality,
            )
        {
            return;
        }

        if !self.intersects_clip(rect, transform) {
            return;
        }
        self.mark_drawn_rect_inflated(rect, transform, 2.0);
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        self.pixmap.draw_pixmap(
            0,
            0,
            pixmap.as_ref(),
            &paint,
            affine_to_skia(composite_transform),
            clip_mask,
        );
    }

    fn try_fill_image_fallback<T>(
        &mut self,
        shape: &impl Shape,
        fill_rule: FillRule,
        image_pixmap: &Pixmap,
        image: &peniko::ImageBrush<T>,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) -> bool
    where
        T: Borrow<ImageData>,
    {
        if !image_brush_has_mixed_extend(image) {
            return false;
        }
        let Some(path) = shape_to_path(shape) else {
            return false;
        };

        let device_bounds = self
            .device_transform()
            .transform_rect_bbox(shape.bounding_box());
        let device_bounds = self
            .clip
            .map_or(device_bounds, |clip| clip.intersect(device_bounds));
        let Some(bounds) = rect_to_int_rect(device_bounds) else {
            return true;
        };
        let x0 = bounds.x().max(0);
        let y0 = bounds.y().max(0);
        let x1 = (bounds.x() + i32::try_from(bounds.width()).expect("width fits in i32"))
            .min(i32::try_from(self.pixmap.width()).expect("pixmap width fits in i32"));
        let y1 = (bounds.y() + i32::try_from(bounds.height()).expect("height fits in i32"))
            .min(i32::try_from(self.pixmap.height()).expect("pixmap height fits in i32"));
        if x0 >= x1 || y0 >= y1 {
            return true;
        }

        let local_width = u32::try_from(x1 - x0).expect("local width fits u32");
        let local_height = u32::try_from(y1 - y0).expect("local height fits u32");
        let mut coverage = match Mask::new(local_width, local_height) {
            Some(mask) => mask,
            None => return false,
        };
        coverage.fill_path(
            &path,
            fill_rule,
            self.anti_alias,
            self.skia_transform()
                .post_translate(-(x0 as f32), -(y0 as f32)),
        );

        let mut pixmap = match Pixmap::new(local_width, local_height) {
            Some(pixmap) => pixmap,
            None => return false,
        };
        let sample_transform = brush_transform.unwrap_or(Affine::IDENTITY);
        let sample_origin = sample_transform * Point::new(f64::from(x0) + 0.5, f64::from(y0) + 0.5);
        let sample_dx = Vec2::new(
            sample_transform.as_coeffs()[0],
            sample_transform.as_coeffs()[1],
        );
        let sample_dy = Vec2::new(
            sample_transform.as_coeffs()[2],
            sample_transform.as_coeffs()[3],
        );
        let coverage_data = coverage.data();
        let pixels = pixmap.pixels_mut();
        let stride = usize_from_u32(local_width);
        let alpha = opacity_to_u8(opacity);

        if sample_dx.y == 0.0 && sample_dy.x == 0.0 {
            let source_pixels = image_pixmap.pixels();
            let source_width = usize_from_u32(image_pixmap.width());
            match image_quality_to_filter_quality(image.sampler.quality) {
                FilterQuality::Nearest => {
                    let x_samples = nearest_axis_samples(
                        f64_to_f32(sample_origin.x),
                        f64_to_f32(sample_dx.x),
                        local_width,
                        image_pixmap.width(),
                        image.sampler.x_extend,
                    );
                    let y_samples = nearest_axis_samples(
                        f64_to_f32(sample_origin.y),
                        f64_to_f32(sample_dy.y),
                        local_height,
                        image_pixmap.height(),
                        image.sampler.y_extend,
                    );
                    for local_y in 0..local_height {
                        let y_sample = y_samples[usize_from_u32(local_y)];
                        for local_x in 0..local_width {
                            let idx = usize_from_u32(local_y) * stride + usize_from_u32(local_x);
                            let coverage_alpha = coverage_data[idx];
                            if coverage_alpha == 0 {
                                continue;
                            }
                            let x_sample = x_samples[usize_from_u32(local_x)];
                            let sampled = pixmap_pixel_or_transparent(
                                source_pixels,
                                source_width,
                                x_sample.index,
                                y_sample.index,
                            );
                            pixels[idx] = scale_premultiplied_color(
                                sampled,
                                mul_div_255(alpha, coverage_alpha),
                            );
                        }
                    }
                    self.mark_drawn_rect_inflated(shape.bounding_box(), self.transform, 2.0);
                    self.materialize_simple_clip_mask();
                    let clip_mask = self.clip.is_some().then_some(&self.mask);
                    self.pixmap.draw_pixmap(
                        x0,
                        y0,
                        pixmap.as_ref(),
                        &PixmapPaint {
                            opacity: 1.0,
                            blend_mode,
                            quality: FilterQuality::Nearest,
                        },
                        Transform::identity(),
                        clip_mask,
                    );
                    return true;
                }
                FilterQuality::Bilinear => {
                    let x_samples = bilinear_axis_samples(
                        f64_to_f32(sample_origin.x),
                        f64_to_f32(sample_dx.x),
                        local_width,
                        image_pixmap.width(),
                        image.sampler.x_extend,
                    );
                    let y_samples = bilinear_axis_samples(
                        f64_to_f32(sample_origin.y),
                        f64_to_f32(sample_dy.y),
                        local_height,
                        image_pixmap.height(),
                        image.sampler.y_extend,
                    );
                    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                    for local_y in 0..local_height {
                        let y_sample = y_samples[usize_from_u32(local_y)];
                        for local_x in 0..local_width {
                            let idx = usize_from_u32(local_y) * stride + usize_from_u32(local_x);
                            let coverage_alpha = coverage_data[idx];
                            if coverage_alpha == 0 {
                                continue;
                            }
                            let x_sample = x_samples[usize_from_u32(local_x)];
                            let c00 = premul_to_rgba_f32(pixmap_pixel_or_transparent(
                                source_pixels,
                                source_width,
                                x_sample.i0,
                                y_sample.i0,
                            ));
                            let c10 = premul_to_rgba_f32(pixmap_pixel_or_transparent(
                                source_pixels,
                                source_width,
                                x_sample.i1,
                                y_sample.i0,
                            ));
                            let c01 = premul_to_rgba_f32(pixmap_pixel_or_transparent(
                                source_pixels,
                                source_width,
                                x_sample.i0,
                                y_sample.i1,
                            ));
                            let c11 = premul_to_rgba_f32(pixmap_pixel_or_transparent(
                                source_pixels,
                                source_width,
                                x_sample.i1,
                                y_sample.i1,
                            ));
                            let mut rgba = [0.0; 4];
                            for i in 0..4 {
                                let top = lerp(c00[i], c10[i], x_sample.t);
                                let bottom = lerp(c01[i], c11[i], x_sample.t);
                                rgba[i] = lerp(top, bottom, y_sample.t);
                            }
                            let sampled = premul_from_rgba_f32(rgba);
                            pixels[idx] = scale_premultiplied_color(
                                sampled,
                                mul_div_255(alpha, coverage_alpha),
                            );
                        }
                    }
                    self.mark_drawn_rect_inflated(shape.bounding_box(), self.transform, 2.0);
                    self.materialize_simple_clip_mask();
                    let clip_mask = self.clip.is_some().then_some(&self.mask);
                    self.pixmap.draw_pixmap(
                        x0,
                        y0,
                        pixmap.as_ref(),
                        &PixmapPaint {
                            opacity: 1.0,
                            blend_mode,
                            quality: FilterQuality::Nearest,
                        },
                        Transform::identity(),
                        clip_mask,
                    );
                    return true;
                }
                FilterQuality::Bicubic => {}
            }
        }

        let mut row_point = sample_origin;
        for local_y in 0..local_height {
            let mut point = row_point;
            for local_x in 0..local_width {
                let idx = usize_from_u32(local_y) * stride + usize_from_u32(local_x);
                let coverage_alpha = coverage_data[idx];
                if coverage_alpha != 0 {
                    let sampled = sample_image_brush_at(image_pixmap, image, point);
                    pixels[idx] =
                        scale_premultiplied_color(sampled, mul_div_255(alpha, coverage_alpha));
                }
                point += sample_dx;
            }
            row_point += sample_dy;
        }

        self.mark_drawn_rect_inflated(shape.bounding_box(), self.transform, 2.0);
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        self.pixmap.draw_pixmap(
            x0,
            y0,
            pixmap.as_ref(),
            &PixmapPaint {
                opacity: 1.0,
                blend_mode,
                quality: FilterQuality::Nearest,
            },
            Transform::identity(),
            clip_mask,
        );
        true
    }

    pub(super) fn fill_image_with_pixmap_and_mode<T>(
        &mut self,
        shape: &impl Shape,
        fill_rule: FillRule,
        image_pixmap: &Pixmap,
        image: &peniko::ImageBrush<T>,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) where
        T: Borrow<ImageData>,
    {
        if self.try_fill_image_fallback(
            shape,
            fill_rule,
            image_pixmap,
            image,
            brush_transform,
            opacity,
            blend_mode,
        ) {
            return;
        }

        let paint = Paint {
            anti_alias: self.anti_alias,
            shader: Pattern::new(
                image_pixmap.as_ref(),
                image_brush_spread_mode(image),
                image_quality_to_filter_quality(image.sampler.quality),
                image.sampler.alpha * opacity,
                affine_to_skia(brush_transform.unwrap_or(Affine::IDENTITY)),
            ),
            blend_mode,
            ..Default::default()
        };
        self.mark_drawn_rect_inflated(shape.bounding_box(), self.transform, 2.0);
        // The native aliased rectangle shortcut truncates fractional edges.
        if self.anti_alias
            && let Some(rect) = shape.as_rect()
        {
            if !self.try_fill_rect_with_paint_fast(rect, &paint) {
                let rect = try_ret!(to_skia_rect(rect));
                self.materialize_simple_clip_mask();
                let clip_mask = self.clip.is_some().then_some(&self.mask);
                self.pixmap
                    .fill_rect(rect, &paint, self.skia_transform(), clip_mask);
            }
        } else {
            let path = try_ret!(shape_to_path(shape));
            self.materialize_simple_clip_mask();
            let clip_mask = self.clip.is_some().then_some(&self.mask);
            self.pixmap
                .fill_path(&path, &paint, fill_rule, self.skia_transform(), clip_mask);
        }
    }

    pub(super) fn stroke_image_with_pixmap_and_mode<T>(
        &mut self,
        shape: &impl Shape,
        image_pixmap: &Pixmap,
        image: &peniko::ImageBrush<T>,
        stroke: &KurboStroke,
        brush_transform: Option<Affine>,
        opacity: f32,
        blend_mode: TinyBlendMode,
    ) where
        T: Borrow<ImageData>,
    {
        if image_brush_has_mixed_extend(image) {
            return;
        }

        let path = try_ret!(shape_to_path(shape));
        self.mark_stroke_bounds(shape, stroke);
        let stroke = kurbo_stroke_to_tiny_stroke(stroke);
        self.materialize_simple_clip_mask();
        let clip_mask = self.clip.is_some().then_some(&self.mask);
        let paint = Paint {
            anti_alias: self.anti_alias,
            shader: Pattern::new(
                image_pixmap.as_ref(),
                image_brush_spread_mode(image),
                image_quality_to_filter_quality(image.sampler.quality),
                image.sampler.alpha * opacity,
                affine_to_skia(brush_transform.unwrap_or(Affine::IDENTITY)),
            ),
            blend_mode,
            ..Default::default()
        };
        self.pixmap
            .stroke_path(&path, &paint, &stroke, self.skia_transform(), clip_mask);
    }
}
pub(super) fn image_quality_to_filter_quality(quality: ImageQuality) -> FilterQuality {
    match quality {
        ImageQuality::Low => FilterQuality::Nearest,
        ImageQuality::Medium | ImageQuality::High => FilterQuality::Bilinear,
    }
}

fn realize_image_pixmap(image: &ImageData) -> Option<Pixmap> {
    if image.format.size_in_bytes(image.width, image.height)? != image.data.len() {
        return None;
    }
    let mut pixmap = Pixmap::new(image.width, image.height)?;
    let (src_pixels, _) = image.data.data().as_chunks::<4>();
    for (pixel, &bytes) in pixmap.pixels_mut().iter_mut().zip(src_pixels) {
        let [r, g, b, a] = match image.format {
            peniko::ImageFormat::Rgba8 => bytes,
            peniko::ImageFormat::Bgra8 => [bytes[2], bytes[1], bytes[0], bytes[3]],
            _ => return None,
        };
        *pixel = match image.alpha_type {
            peniko::ImageAlphaType::Alpha => tiny_skia::Color::from_rgba8(r, g, b, a)
                .premultiply()
                .to_color_u8(),
            peniko::ImageAlphaType::AlphaPremultiplied => {
                PremultipliedColorU8::from_rgba(r, g, b, a)?
            }
        };
    }
    Some(pixmap)
}

pub(super) fn cache_image_pixmap<T>(
    caches: &mut RendererCaches,
    cache_color: CacheColor,
    image: &peniko::ImageBrush<T>,
) -> Option<Arc<Pixmap>>
where
    T: Borrow<ImageData>,
{
    let image_data = image.image.borrow();
    let image_id = ImageCacheKey::new(image_data);
    if let Some((entry_color, pixmap)) = caches.image_cache.get_mut(&image_id) {
        *entry_color = cache_color;
        return Some(pixmap.clone());
    }

    let pixmap = Arc::new(realize_image_pixmap(image_data)?);
    caches
        .image_cache
        .insert(image_id, (cache_color, pixmap.clone()));
    Some(pixmap)
}

fn resize_pixmap(
    source: &Pixmap,
    width: u32,
    height: u32,
    quality: ImageQuality,
) -> Option<Pixmap> {
    let mut scaled = Pixmap::new(width, height)?;
    let paint = PixmapPaint {
        opacity: 1.0,
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: image_quality_to_filter_quality(quality),
    };
    let transform = Transform::from_scale(
        f64_to_f32(f64::from(width) / f64::from(source.width())),
        f64_to_f32(f64::from(height) / f64::from(source.height())),
    );
    scaled.draw_pixmap(0, 0, source.as_ref(), &paint, transform, None);
    Some(scaled)
}

pub(super) fn cache_scaled_image_pixmap<T>(
    caches: &mut RendererCaches,
    cache_color: CacheColor,
    image: &peniko::ImageBrush<T>,
    width: u32,
    height: u32,
) -> Option<Arc<Pixmap>>
where
    T: Borrow<ImageData>,
{
    let image_id = ImageCacheKey::new(image.image.borrow());
    let key = ScaledImageCacheKey {
        image: image_id,
        width,
        height,
        quality: discriminant(&image.sampler.quality),
    };
    if let Some((entry_color, pixmap)) = caches.scaled_image_cache.get_mut(&key) {
        *entry_color = cache_color;
        return Some(pixmap.clone());
    }

    let source = cache_image_pixmap(caches, cache_color, image)?;
    let scaled = Arc::new(resize_pixmap(
        &source,
        width,
        height,
        image.sampler.quality,
    )?);
    caches
        .scaled_image_cache
        .insert(key, (cache_color, scaled.clone()));
    Some(scaled)
}

fn cached_image_rect_size<T>(
    image: &peniko::ImageBrush<T>,
    rect: Rect,
    brush_transform: Option<Affine>,
) -> Option<(u32, u32)>
where
    T: Borrow<ImageData>,
{
    (brush_transform.is_none()
        && image.sampler.x_extend == Extend::Pad
        && image.sampler.y_extend == Extend::Pad)
        .then_some(())?;
    let width = nearly_integral(rect.width())?;
    let height = nearly_integral(rect.height())?;
    (width > 0 && height > 0).then_some((
        u32::try_from(width).expect("positive width fits u32"),
        u32::try_from(height).expect("positive height fits u32"),
    ))
}

pub(super) fn render_cached_image_rect<T>(
    caches: &mut RendererCaches,
    cache_color: CacheColor,
    layer: &mut Layer<'_>,
    image: &peniko::ImageBrush<T>,
    rect: Rect,
    transform: Affine,
    brush_transform: Option<Affine>,
    opacity: f32,
    blend_mode: TinyBlendMode,
) -> bool
where
    T: Borrow<ImageData>,
{
    let Some((width, height)) = cached_image_rect_size(image, rect, brush_transform) else {
        return false;
    };
    let Some(pixmap) = cache_scaled_image_pixmap(caches, cache_color, image, width, height) else {
        return false;
    };
    layer.draw_pixmap_rect(
        &pixmap,
        rect,
        transform,
        PixmapPaint {
            opacity: image.sampler.alpha * opacity,
            blend_mode,
            quality: image_quality_to_filter_quality(image.sampler.quality),
        },
    );
    true
}

pub(super) fn image_brush_pixmap<T>(image: &peniko::ImageBrush<T>) -> Option<Pixmap>
where
    T: Borrow<ImageData>,
{
    realize_image_pixmap(image.image.borrow())
}

fn image_brush_has_mixed_extend<T>(image: &peniko::ImageBrush<T>) -> bool {
    image.sampler.x_extend != image.sampler.y_extend
}

fn image_brush_spread_mode<T>(image: &peniko::ImageBrush<T>) -> SpreadMode {
    debug_assert!(
        !image_brush_has_mixed_extend(image),
        "mixed-axis image brushes must use the custom fallback path"
    );
    to_spread_mode(image.sampler.x_extend)
}

fn extend_image_axis(coord: f32, size: u32, extend: Extend) -> Option<f32> {
    let size = size as f32;
    if size <= 0.0 {
        return None;
    }
    Some(match extend {
        Extend::Pad => coord.clamp(0.0, size - 1.0),
        Extend::Repeat => coord.rem_euclid(size),
        Extend::Reflect => {
            let period = size * 2.0;
            let value = coord.rem_euclid(period);
            if value < size {
                value
            } else {
                period - value - 1.0
            }
        }
    })
}

fn premul_to_rgba_f32(color: PremultipliedColorU8) -> [f32; 4] {
    [
        f32::from(color.red()) / 255.0,
        f32::from(color.green()) / 255.0,
        f32::from(color.blue()) / 255.0,
        f32::from(color.alpha()) / 255.0,
    ]
}

#[derive(Clone, Copy)]
struct NearestAxisSample {
    index: Option<u32>,
}

#[derive(Clone, Copy)]
struct BilinearAxisSample {
    i0: Option<u32>,
    i1: Option<u32>,
    t: f32,
}

fn transparent_premul() -> PremultipliedColorU8 {
    PremultipliedColorU8::from_rgba(0, 0, 0, 0).expect("transparent is valid")
}

fn premul_from_rgba_f32(rgba: [f32; 4]) -> PremultipliedColorU8 {
    tiny_skia::Color::from_rgba(
        rgba[0].clamp(0.0, 1.0),
        rgba[1].clamp(0.0, 1.0),
        rgba[2].clamp(0.0, 1.0),
        rgba[3].clamp(0.0, 1.0),
    )
    .expect("sampled image color must be valid")
    .premultiply()
    .to_color_u8()
}

fn nearest_axis_samples(
    start: f32,
    step: f32,
    out_len: u32,
    source_len: u32,
    extent: Extend,
) -> Vec<NearestAxisSample> {
    let mut value = start;
    let mut out = Vec::with_capacity(usize_from_u32(out_len));
    for _ in 0..out_len {
        let index = extend_image_axis(value.floor(), source_len, extent)
            .map(|coord| u32::try_from(f32_to_i32(coord.round())).expect("wrapped index fits u32"));
        out.push(NearestAxisSample { index });
        value += step;
    }
    out
}

fn bilinear_axis_samples(
    start: f32,
    step: f32,
    out_len: u32,
    source_len: u32,
    extent: Extend,
) -> Vec<BilinearAxisSample> {
    let mut value = start;
    let mut out = Vec::with_capacity(usize_from_u32(out_len));
    for _ in 0..out_len {
        let pos = value - 0.5;
        let p0 = pos.floor();
        let t = pos - p0;
        let i0 = extend_image_axis(p0, source_len, extent)
            .map(|coord| u32::try_from(f32_to_i32(coord.round())).expect("wrapped index fits u32"));
        let i1 = extend_image_axis(p0 + 1.0, source_len, extent)
            .map(|coord| u32::try_from(f32_to_i32(coord.round())).expect("wrapped index fits u32"));
        out.push(BilinearAxisSample { i0, i1, t });
        value += step;
    }
    out
}

fn pixmap_pixel_or_transparent(
    pixels: &[PremultipliedColorU8],
    width: usize,
    x: Option<u32>,
    y: Option<u32>,
) -> PremultipliedColorU8 {
    match (x, y) {
        (Some(x), Some(y)) => pixels[usize_from_u32(y) * width + usize_from_u32(x)],
        _ => transparent_premul(),
    }
}

fn sample_image_brush_at<T>(
    pixmap: &Pixmap,
    image: &peniko::ImageBrush<T>,
    point: Point,
) -> PremultipliedColorU8
where
    T: Borrow<ImageData>,
{
    let quality = image_quality_to_filter_quality(image.sampler.quality);
    let opacity = opacity_to_u8(image.sampler.alpha);
    let width = pixmap.width();
    let height = pixmap.height();
    let sample = |x: f32, y: f32| -> PremultipliedColorU8 {
        let Some(x) = extend_image_axis(x, width, image.sampler.x_extend) else {
            return PremultipliedColorU8::from_rgba(0, 0, 0, 0).expect("transparent is valid");
        };
        let Some(y) = extend_image_axis(y, height, image.sampler.y_extend) else {
            return PremultipliedColorU8::from_rgba(0, 0, 0, 0).expect("transparent is valid");
        };
        pixmap
            .pixel(
                u32::try_from(f32_to_i32(x.round())).expect("wrapped x must fit u32"),
                u32::try_from(f32_to_i32(y.round())).expect("wrapped y must fit u32"),
            )
            .unwrap_or_else(|| tiny_skia::Color::TRANSPARENT.premultiply().to_color_u8())
    };

    let color = match quality {
        FilterQuality::Nearest => sample(f64_to_f32(point.x).floor(), f64_to_f32(point.y).floor()),
        FilterQuality::Bilinear => {
            let x = f64_to_f32(point.x) - 0.5;
            let y = f64_to_f32(point.y) - 0.5;
            let x0 = x.floor();
            let y0 = y.floor();
            let tx = x - x0;
            let ty = y - y0;
            let c00 = premul_to_rgba_f32(sample(x0, y0));
            let c10 = premul_to_rgba_f32(sample(x0 + 1.0, y0));
            let c01 = premul_to_rgba_f32(sample(x0, y0 + 1.0));
            let c11 = premul_to_rgba_f32(sample(x0 + 1.0, y0 + 1.0));
            let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
            let mut rgba = [0.0; 4];
            for i in 0..4 {
                let top = lerp(c00[i], c10[i], tx);
                let bottom = lerp(c01[i], c11[i], tx);
                rgba[i] = lerp(top, bottom, ty);
            }
            premul_from_rgba_f32(rgba)
        }
        FilterQuality::Bicubic => sample(f64_to_f32(point.x), f64_to_f32(point.y)),
    };

    scale_premultiplied_color(color, opacity)
}
