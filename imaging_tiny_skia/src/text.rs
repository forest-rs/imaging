// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::composite::{TinyBlendMode, apply_layer, root_rect_to_local_int_rect};
use super::geometry::{
    affine_scale_components, f32_to_i32, f64_to_f32, integer_translation, rect_to_int_rect,
};
use super::layers::{Layer, apply_alpha_mask_from_pixmap, clone_pixmap_region};
use super::pixels::{LayerPixmap, mul_div_255};
use super::renderer::{CacheColor, RendererCaches};
use crate::FxHashMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
#[cfg(feature = "libm")]
#[allow(unused_imports, reason = "std provides inherent float methods")]
use core_maths::CoreFloat as _;
use imaging::{GlyphRunRef, GlyphStyle};
use kurbo::{Affine, BezPath, Join, Point, Rect, Vec2};
use peniko::Color;
use peniko::kurbo::{PathEl, Size};
#[cfg(feature = "std")]
use std::time::{Duration, Instant};
use swash::FontRef;
use swash::scale::image::Content;
use swash::scale::{Render, Source, StrikeWith};
use swash::zeno::Format;
use tiny_skia::{FillRule, FilterQuality, Pixmap};

/// Identifies a rasterized glyph by font face, glyph ID, size, subpixel position,
/// hinting, variation coordinates, and synthetic style.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct GlyphCacheKey {
    font_blob_id: u64,
    font_index: u32,
    normalized_coords: Option<Arc<[i16]>>,
    glyph_id: u16,
    font_size_bits: u32,
    pub(super) x_bin: u8,
    pub(super) y_bin: u8,
    hint: bool,
    embolden_x_bits: u64,
    embolden_y_bits: u64,
    skew_bits: u32,
}

pub(super) struct GlyphKeyInput {
    pub(super) font_blob_id: u64,
    pub(super) font_index: u32,
    pub(super) normalized_coords: Option<Arc<[i16]>>,
    pub(super) glyph_id: u16,
    pub(super) font_size: f32,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) hint: bool,
    pub(super) embolden: Vec2,
    pub(super) skew: Option<f32>,
}

const GLYPH_SUBPIXEL_BINS: f32 = 8.0;

impl GlyphCacheKey {
    // Integer placement belongs to the draw. Signed fract() on an absolute
    // position would give different masks for -0.5 and 0.5 under the same key.
    fn raster_offset(&self) -> swash::zeno::Vector {
        swash::zeno::Vector::new(
            f32::from(self.x_bin) / GLYPH_SUBPIXEL_BINS,
            f32::from(self.y_bin) / GLYPH_SUBPIXEL_BINS,
        )
    }

    pub(super) fn new(input: GlyphKeyInput) -> (Self, f32, f32) {
        let font_size_bits = input.font_size.to_bits();
        let x_floor = input.x.floor();
        let y_floor = if input.hint {
            input.y.round()
        } else {
            input.y.floor()
        };
        let x_fract = input.x - x_floor;
        let y_fract = input.y - y_floor;
        let max_bin = GLYPH_SUBPIXEL_BINS - 1.0;
        // Use finer subpixel positioning so small text tracks Skia more closely.
        let x_bin = u8::try_from(f32_to_i32(
            (x_fract * GLYPH_SUBPIXEL_BINS).min(max_bin).round(),
        ))
        .expect("x subpixel bin must fit in u8");
        let y_bin = if input.hint {
            0
        } else {
            u8::try_from(f32_to_i32(
                (y_fract * GLYPH_SUBPIXEL_BINS).min(max_bin).round(),
            ))
            .expect("y subpixel bin must fit in u8")
        };
        let skew_bits = input.skew.unwrap_or(0.0).to_bits();

        (
            Self {
                font_blob_id: input.font_blob_id,
                font_index: input.font_index,
                normalized_coords: input.normalized_coords,
                glyph_id: input.glyph_id,
                font_size_bits,
                x_bin,
                y_bin,
                hint: input.hint,
                embolden_x_bits: input.embolden.x.to_bits(),
                embolden_y_bits: input.embolden.y.to_bits(),
                skew_bits,
            },
            x_floor,
            y_floor,
        )
    }
}

pub(super) type GlyphCacheMap = FxHashMap<(GlyphCacheKey, u32), GlyphCacheEntry>;

const GLYPH_FILTER_PAD: u32 = 1;

struct GlyphRasterRequest<'a> {
    cache_color: CacheColor,
    cache_key: GlyphCacheKey,
    color: Color,
    font_ref: FontRef<'a>,
    font_size: f32,
    hint: bool,
    embolden: Vec2,
    skew: Option<f32>,
}

fn cache_glyph(caches: &mut RendererCaches, request: GlyphRasterRequest<'_>) -> Option<Arc<Glyph>> {
    let c = request.color.to_rgba8();
    #[cfg(feature = "std")]
    let now = Instant::now();

    if let Some(entry) = caches
        .glyph_cache
        .get_mut(&(request.cache_key.clone(), c.to_u32()))
    {
        entry.cache_color = request.cache_color;
        #[cfg(feature = "std")]
        {
            entry.last_touched = now;
        }
        let opt_glyph = entry.glyph.clone();
        return opt_glyph;
    }

    cache_glyph_miss(
        caches,
        request,
        c.to_u32(),
        #[cfg(feature = "std")]
        now,
    )
}

// Swash's faux bold shifts contours and uses a different strength convention.
// Expand with Kurbo instead, matching the Vello adapters before rasterization.
fn outline_path(outline: &swash::scale::outline::Outline, embolden: Vec2) -> BezPath {
    use swash::zeno::{Command, PathData as _};
    let point = |p: swash::zeno::Point| Point::new(f64::from(p.x), f64::from(p.y));
    let path: BezPath = outline
        .path()
        .commands()
        .map(|command| match command {
            Command::MoveTo(p) => PathEl::MoveTo(point(p)),
            Command::LineTo(p) => PathEl::LineTo(point(p)),
            Command::QuadTo(a, b) => PathEl::QuadTo(point(a), point(b)),
            Command::CurveTo(a, b, c) => PathEl::CurveTo(point(a), point(b), point(c)),
            Command::Close => PathEl::ClosePath,
        })
        .collect();
    if embolden == Vec2::ZERO {
        return path;
    }
    kurbo::expand_path(
        &path,
        kurbo::Diagonal2::new(embolden.x, embolden.y),
        Join::Miter,
        4.0,
        0.1,
    )
}

fn raster_emboldened_outline(
    outline: &swash::scale::outline::Outline,
    request: &GlyphRasterRequest<'_>,
) -> swash::scale::image::Image {
    use swash::zeno::{Command, Origin};
    let expanded = outline_path(outline, request.embolden);
    let point = |p: Point| swash::zeno::Point::new(f64_to_f32(p.x), f64_to_f32(p.y));
    let commands: Vec<_> = expanded
        .elements()
        .iter()
        .map(|element| match *element {
            PathEl::MoveTo(p) => Command::MoveTo(point(p)),
            PathEl::LineTo(p) => Command::LineTo(point(p)),
            PathEl::QuadTo(a, b) => Command::QuadTo(point(a), point(b)),
            PathEl::CurveTo(a, b, c) => Command::CurveTo(point(a), point(b), point(c)),
            PathEl::ClosePath => Command::Close,
        })
        .collect();
    let transform = request.skew.map(|angle| {
        swash::zeno::Transform::skew(
            swash::zeno::Angle::from_degrees(angle),
            swash::zeno::Angle::ZERO,
        )
    });
    let offset = request.cache_key.raster_offset();
    let mut data = Vec::new();
    let placement = swash::zeno::Mask::new(&commands)
        .format(Format::Alpha)
        .origin(Origin::BottomLeft)
        .transform(transform)
        .offset(offset)
        .render_offset(offset)
        .inspect(|format, width, height| data.resize(format.buffer_size(width, height), 0))
        .render_into(&mut data, None);
    swash::scale::image::Image {
        source: Source::Outline,
        content: Content::Mask,
        placement,
        data,
    }
}

#[cold]
#[inline(never)]
fn cache_glyph_miss(
    caches: &mut RendererCaches,
    request: GlyphRasterRequest<'_>,
    color_key: u32,
    #[cfg(feature = "std")] now: Instant,
) -> Option<Arc<Glyph>> {
    let c = request.color.to_rgba8();
    let mut scaler = caches
        .scale_context
        .builder(request.font_ref)
        .size(request.font_size)
        .hint(request.hint)
        .normalized_coords(
            request
                .cache_key
                .normalized_coords
                .as_deref()
                .unwrap_or_default(),
        )
        .build();

    let sources: &[Source] = if request.embolden == Vec2::ZERO {
        &[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ]
    } else {
        // Synthetic weight affects monochrome outlines only.
        &[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
        ]
    };
    let mut render = Render::new(sources);
    render
        .format(Format::Alpha)
        .offset(request.cache_key.raster_offset());
    if let Some(angle) = request.skew {
        render.transform(Some(swash::zeno::Transform::skew(
            swash::zeno::Angle::from_degrees(angle),
            swash::zeno::Angle::ZERO,
        )));
    }
    let image = render
        .render(&mut scaler, request.cache_key.glyph_id)
        .or_else(|| {
            let outline = scaler.scale_outline(request.cache_key.glyph_id)?;
            Some(raster_emboldened_outline(&outline, &request))
        })?;

    let result = if image.placement.width == 0 || image.placement.height == 0 {
        // We can't create an empty `Pixmap`
        None
    } else {
        let pad = GLYPH_FILTER_PAD;
        let pad_usize = pad as usize;
        let padded_width = image.placement.width.checked_add(pad * 2)?;
        let padded_height = image.placement.height.checked_add(pad * 2)?;
        let mut pixmap = Pixmap::new(padded_width, padded_height)?;
        match image.content {
            Content::Mask => {
                let width = image.placement.width as usize;
                let padded_width = padded_width as usize;
                let pixels = pixmap.pixels_mut();
                for (row_idx, row) in image.data.chunks_exact(width).enumerate() {
                    let dst_row = (row_idx + pad_usize) * padded_width + pad_usize;
                    for (col_idx, &alpha) in row.iter().enumerate() {
                        pixels[dst_row + col_idx] =
                            tiny_skia::Color::from_rgba8(c.r, c.g, c.b, mul_div_255(c.a, alpha))
                                .premultiply()
                                .to_color_u8();
                    }
                }
            }
            Content::Color => {
                let width = image.placement.width as usize;
                let padded_width = padded_width as usize;
                let pixels = pixmap.pixels_mut();
                for (row_idx, row) in image.data.chunks_exact(width * 4).enumerate() {
                    let dst_row = (row_idx + pad_usize) * padded_width + pad_usize;
                    let (src_pixels, _) = row.as_chunks::<4>();
                    for (col_idx, &[r, g, b, a]) in src_pixels.iter().enumerate() {
                        pixels[dst_row + col_idx] = tiny_skia::Color::from_rgba8(r, g, b, a)
                            .premultiply()
                            .to_color_u8();
                    }
                }
            }
            _ => return None,
        }

        Some(Arc::new(Glyph {
            pixmap: Arc::new(pixmap),
            left: image.placement.left as f32 - pad as f32,
            top: image.placement.top as f32 + pad as f32,
        }))
    };

    caches.glyph_cache.insert(
        (request.cache_key, color_key),
        GlyphCacheEntry {
            cache_color: request.cache_color,
            glyph: result.clone(),
            #[cfg(feature = "std")]
            last_touched: now,
        },
    );

    result
}

pub(super) struct Glyph {
    pixmap: Arc<Pixmap>,
    left: f32,
    top: f32,
}

#[cfg(feature = "std")]
const GLYPH_CACHE_MIN_TTL: Duration = Duration::from_millis(100);

pub(super) struct GlyphCacheEntry {
    pub(super) cache_color: CacheColor,
    pub(super) glyph: Option<Arc<Glyph>>,
    #[cfg(feature = "std")]
    pub(super) last_touched: Instant,
}

pub(super) fn should_retain_glyph_entry(
    entry: &GlyphCacheEntry,
    cache_color: CacheColor,
    #[cfg(feature = "std")] now: Instant,
) -> bool {
    let same_color = entry.cache_color == cache_color;
    #[cfg(feature = "std")]
    {
        same_color || now.duration_since(entry.last_touched) < GLYPH_CACHE_MIN_TTL
    }
    #[cfg(not(feature = "std"))]
    {
        same_color
    }
}

#[derive(Clone, Copy)]
pub(super) struct GlyphTransformComponents {
    pub(super) font_size_scale: f64,
    pub(super) scale_x: f64,
    pub(super) skew_x_degrees: f32,
}

pub(super) fn glyph_transform_components(transform: Affine) -> Option<GlyphTransformComponents> {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    if b != 0.0 || e != 0.0 || f != 0.0 || d <= 0.0 {
        return None;
    }
    Some(GlyphTransformComponents {
        font_size_scale: d,
        scale_x: a / d,
        skew_x_degrees: f64_to_f32((c / d).atan().to_degrees()),
    })
}

pub(super) fn normalize_affine(transform: Affine, include_translation: bool) -> Affine {
    let coeffs = transform.as_coeffs();
    let (scale_x, scale_y, _) = affine_scale_components(transform);
    let tx = if include_translation { coeffs[4] } else { 0.0 };
    let ty = if include_translation { coeffs[5] } else { 0.0 };
    Affine::new([
        if scale_x != 0.0 {
            coeffs[0] / scale_x
        } else {
            0.0
        },
        if scale_x != 0.0 {
            coeffs[1] / scale_x
        } else {
            0.0
        },
        if scale_y != 0.0 {
            coeffs[2] / scale_y
        } else {
            0.0
        },
        if scale_y != 0.0 {
            coeffs[3] / scale_y
        } else {
            0.0
        },
        tx,
        ty,
    ])
}

fn draw_solid_color_glyphs_into_layer<'a>(
    caches: &mut RendererCaches,
    layer: &mut Layer<'_>,
    cache_color: CacheColor,
    origin: Point,
    run: GlyphRunRef<'a>,
    glyphs: &[imaging::record::Glyph],
    brush_color: Color,
) {
    let font = run.font;
    let text_transform = run.transform;
    let (_, _, raster_scale) = affine_scale_components(text_transform);
    let effective_raster_scale = raster_scale;
    let oversample = if raster_scale > 0.0 {
        effective_raster_scale / raster_scale
    } else {
        1.0
    };
    let glyph_transform = run.glyph_transform.and_then(glyph_transform_components);
    let glyph_scale_x = glyph_transform.map_or(1.0, |transform| transform.scale_x);
    let base_transform = normalize_affine(text_transform, false) * Affine::scale(1.0 / oversample);
    let draw_transform = base_transform * Affine::scale_non_uniform(glyph_scale_x, 1.0);
    let raster_origin = base_transform.inverse() * (text_transform * origin);
    let font_ref = match FontRef::from_index(font.data.data(), font.index as usize) {
        Some(f) => f,
        None => return,
    };
    let font_blob_id = font.data.id();
    let skew = glyph_transform.map(|transform| transform.skew_x_degrees);
    let glyph_font_size_scale = glyph_transform.map_or(1.0, |transform| transform.font_size_scale);
    let outline_scale = effective_raster_scale * glyph_font_size_scale;
    let scaled_font_size = run.font_size * f64_to_f32(outline_scale);
    let embolden = run.font_embolden * outline_scale;

    // Share one coordinate slice across the run. The default instance needs no allocation.
    let coords = (!run.normalized_coords.is_empty()).then(|| Arc::from(run.normalized_coords));
    for glyph in glyphs {
        let glyph_x = f64_to_f32(raster_origin.x + glyph.x as f64 * effective_raster_scale);
        let glyph_y = f64_to_f32(raster_origin.y + glyph.y as f64 * effective_raster_scale);
        let glyph_id = match u16::try_from(glyph.id) {
            Ok(value) => value,
            Err(_) => continue,
        };
        if (!run.anti_aliasing.is_enabled() || matches!(run.style, GlyphStyle::Stroke(_)))
            && let Some(outline) = caches
                .scale_context
                .builder(font_ref)
                .size(run.font_size)
                .hint(run.pixel_snap.hints())
                .normalized_coords(run.normalized_coords)
                .build()
                .scale_outline(glyph_id)
        {
            // Swash outlines are y-up. Stroke in run space so a glyph-local
            // transform changes the outline but leaves the pen width alone.
            let position = origin + Vec2::new(f64::from(glyph.x), f64::from(glyph.y));
            let path = Affine::translate(position.to_vec2())
                * run.glyph_transform.unwrap_or(Affine::IDENTITY)
                * Affine::FLIP_Y
                * outline_path(&outline, run.font_embolden);
            let coverage = match run.style {
                GlyphStyle::Fill => path,
                GlyphStyle::Stroke(stroke) => {
                    kurbo::stroke(path.iter(), stroke, &kurbo::StrokeOpts::default(), 0.1)
                }
            };
            let previous = (layer.transform, layer.anti_alias);
            layer.transform = text_transform;
            layer.anti_alias = run.anti_aliasing.is_enabled();
            layer.fill(&coverage, brush_color);
            (layer.transform, layer.anti_alias) = previous;
            continue;
        }
        let (cache_key, new_x, new_y) = GlyphCacheKey::new(GlyphKeyInput {
            font_blob_id,
            font_index: font.index,
            normalized_coords: coords.clone(),
            glyph_id,
            font_size: scaled_font_size,
            x: glyph_x,
            y: glyph_y,
            hint: run.pixel_snap.hints(),
            embolden,
            skew,
        });

        let cached = cache_glyph(
            caches,
            GlyphRasterRequest {
                cache_color,
                color: brush_color,
                font_ref,
                font_size: scaled_font_size,
                hint: run.pixel_snap.hints(),
                embolden,
                skew,
                cache_key,
            },
        );

        if let Some(cached) = cached {
            let draw_x = new_x + cached.left;
            let draw_y = new_y - cached.top;
            let transformed_draw_x = if glyph_scale_x != 0.0 {
                draw_x / f64_to_f32(glyph_scale_x)
            } else {
                draw_x
            };
            // Apply transforms outside the rasterizer's scale/skew subset
            // around the positioned glyph, including bitmap-only glyphs.
            let draw_transform = match (run.glyph_transform, glyph_transform) {
                (Some(local), None) if effective_raster_scale > 0.0 => {
                    let anchor = Vec2::new(f64::from(glyph_x), f64::from(glyph_y));
                    draw_transform
                        * Affine::translate(anchor)
                        * Affine::scale(effective_raster_scale)
                        * local
                        * Affine::scale(1.0 / effective_raster_scale)
                        * Affine::translate(-anchor)
                }
                _ => draw_transform,
            };
            let quality = if integer_translation(
                draw_transform,
                f64::from(transformed_draw_x),
                f64::from(draw_y),
            )
            .is_some()
            {
                FilterQuality::Nearest
            } else {
                FilterQuality::Bilinear
            };
            layer.render_pixmap_direct(
                cached.pixmap.as_ref(),
                transformed_draw_x,
                draw_y,
                draw_transform,
                quality,
            );
        }
    }
}

fn draw_brushed_glyphs_into_layer<'a>(
    caches: &mut RendererCaches,
    layer: &mut Layer<'_>,
    cache_color: CacheColor,
    origin: Point,
    run: GlyphRunRef<'a>,
    glyphs: &[imaging::record::Glyph],
) {
    let width = layer.pixmap.width();
    let height = layer.pixmap.height();
    let mut mask_layer = match Layer::new_root(width, height) {
        Ok(layer) => layer,
        Err(_) => return,
    };
    mask_layer.origin = layer.origin;
    let mask_run = GlyphRunRef {
        brush: imaging::BrushRef::Solid(Color::WHITE),
        ..run
    };
    draw_solid_color_glyphs_into_layer(
        caches,
        &mut mask_layer,
        cache_color,
        origin,
        mask_run,
        glyphs,
        Color::WHITE,
    );
    let Some(mask_bounds) = mask_layer.draw_bounds.map(|bounds| {
        bounds.intersect(Rect::from_origin_size(
            layer.origin,
            Size::new(f64::from(width), f64::from(height)),
        ))
    }) else {
        return;
    };
    let Some(mask_bounds) = rect_to_int_rect(mask_bounds) else {
        return;
    };
    let Some(local_bounds) = root_rect_to_local_int_rect(&mask_layer, mask_bounds) else {
        return;
    };
    let Some(local_mask) = clone_pixmap_region(mask_layer.pixmap.as_ref(), local_bounds) else {
        return;
    };
    let mut content_layer = match Layer::new_root(mask_bounds.width(), mask_bounds.height()) {
        Ok(layer) => layer,
        Err(_) => return,
    };
    let canvas_rect = Rect::from_origin_size(
        Point::ZERO,
        Size::new(
            f64::from(mask_bounds.width()),
            f64::from(mask_bounds.height()),
        ),
    );
    let brush_transform =
        Affine::translate((-f64::from(mask_bounds.x()), -f64::from(mask_bounds.y())))
            * run.transform
            * run.brush_transform.unwrap_or(Affine::IDENTITY);
    content_layer.fill_with_brush_transform_and_mode(
        &canvas_rect,
        FillRule::Winding,
        run.brush
            .as_raster()
            .expect("glyph brush was checked before rendering"),
        Some(brush_transform),
        1.0,
        TinyBlendMode::SourceOver,
    );
    apply_alpha_mask_from_pixmap(
        match &mut content_layer.pixmap {
            LayerPixmap::Owned(pixmap) => pixmap,
            LayerPixmap::Borrowed(_) => return,
        },
        local_mask.as_ref(),
    );
    content_layer.origin = Point::new(f64::from(mask_bounds.x()), f64::from(mask_bounds.y()));
    content_layer.draw_bounds = Some(Rect::new(
        f64::from(mask_bounds.x()),
        f64::from(mask_bounds.y()),
        f64::from(mask_bounds.x())
            + f64::from(i32::try_from(mask_bounds.width()).expect("width fits i32")),
        f64::from(mask_bounds.y())
            + f64::from(i32::try_from(mask_bounds.height()).expect("height fits i32")),
    ));
    apply_layer(&content_layer, layer);
}

pub(super) fn draw_glyphs_into_layer<'a>(
    caches: &mut RendererCaches,
    layer: &mut Layer<'_>,
    cache_color: CacheColor,
    origin: Point,
    run: &GlyphRunRef<'a>,
    glyphs: impl Iterator<Item = imaging::record::Glyph> + 'a,
) {
    let glyphs: Vec<_> = glyphs
        .map(|mut glyph| {
            glyph.y = run.baseline_y(glyph.y);
            glyph
        })
        .collect();
    if glyphs.is_empty() {
        return;
    }
    match run.brush {
        imaging::BrushRef::Solid(color) => draw_solid_color_glyphs_into_layer(
            caches,
            layer,
            cache_color,
            origin,
            run.clone(),
            &glyphs,
            Color::from(color),
        ),
        _ => {
            draw_brushed_glyphs_into_layer(
                caches,
                layer,
                cache_color,
                origin,
                run.clone(),
                &glyphs,
            );
        }
    }
}
