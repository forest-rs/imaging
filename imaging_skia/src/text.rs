// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::record;
use skia_safe as sk;

use super::brushes::{brush_to_paint, map_blend_mode};
use super::caches::ImageCache;
use super::geometry::{
    affine_to_matrix, apply_stroke_style, bez_to_sk_path, f64_to_f32, path_with_fill_rule,
    set_matrix,
};
use crate::Error;
use imaging::GlyphRunRef;
use kurbo::Affine;
use std::cell::{RefCell, RefMut};
use std::collections::HashMap;
use std::rc::Rc;

/// Share Skia font and typeface caches across renderer instances.
///
/// This is useful when multiple raster or GPU renderers draw text from the same font set and you
/// want them to reuse the same resolved Skia font state.
#[derive(Clone, Debug)]
pub struct SkiaFontCache {
    inner: Rc<RefCell<FontCache>>,
}

impl Default for SkiaFontCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SkiaFontCache {
    /// Create an empty shared font cache.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RefCell::new(FontCache::new())),
        }
    }

    fn borrow_mut(&self) -> RefMut<'_, FontCache> {
        self.inner.borrow_mut()
    }

    pub(super) fn clear(&self) {
        self.inner.borrow_mut().clear();
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize, usize) {
        self.inner.borrow().counts()
    }
}

fn denormalize_variation_coord(
    normalized_coord: imaging::NormalizedCoord,
    axis: &sk::font_parameters::VariationAxis,
) -> f32 {
    let normalized = (f32::from(normalized_coord) / 16_384.0).clamp(-1.0, 1.0);
    if normalized <= 0.0 {
        axis.def + (axis.def - axis.min) * normalized
    } else {
        axis.def + (axis.max - axis.def) * normalized
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct BaseTypefaceKey {
    font_data_id: u64,
    font_index: u32,
}

#[derive(Clone, Debug)]
struct BaseTypeface {
    typeface: sk::Typeface,
    collection_index: u32,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct TypefaceKey {
    base: BaseTypefaceKey,
    normalized_coords: Vec<imaging::NormalizedCoord>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct FontKey {
    typeface: TypefaceKey,
    font_size_bits: u32,
    hint: bool,
}

#[derive(Debug)]
struct FontCache {
    font_mgr: sk::FontMgr,
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    extracted_font_data: HashMap<BaseTypefaceKey, peniko::FontData>,
    base_typefaces: HashMap<BaseTypefaceKey, BaseTypeface>,
    typefaces: HashMap<TypefaceKey, sk::Typeface>,
    fonts: HashMap<FontKey, sk::Font>,
}

impl FontCache {
    fn new() -> Self {
        Self {
            font_mgr: sk::FontMgr::default(),
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            extracted_font_data: HashMap::new(),
            base_typefaces: HashMap::new(),
            typefaces: HashMap::new(),
            fonts: HashMap::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        self.extracted_font_data.clear();
        self.base_typefaces.clear();
        self.typefaces.clear();
        self.fonts.clear();
    }

    fn font_from_glyph_run(&mut self, glyph_run: &GlyphRunRef<'_>) -> Option<sk::Font> {
        let typeface_key = TypefaceKey {
            base: BaseTypefaceKey {
                font_data_id: glyph_run.font.data.id(),
                font_index: glyph_run.font.index,
            },
            normalized_coords: glyph_run.normalized_coords.to_vec(),
        };
        let font_key = FontKey {
            typeface: typeface_key.clone(),
            font_size_bits: glyph_run.font_size.to_bits(),
            hint: glyph_run.hint,
        };

        if let Some(font) = self.fonts.get(&font_key) {
            Some(font.clone())
        } else {
            let typeface = self.typeface_for_key(&typeface_key, glyph_run.font)?;
            let mut font = sk::Font::from_typeface(typeface, glyph_run.font_size);
            font.set_hinting(if glyph_run.hint {
                sk::FontHinting::Slight
            } else {
                sk::FontHinting::None
            });
            self.fonts.insert(font_key, font.clone());
            Some(font)
        }
    }

    fn typeface_for_key(
        &mut self,
        key: &TypefaceKey,
        font: &peniko::FontData,
    ) -> Option<sk::Typeface> {
        if key.normalized_coords.is_empty() {
            return Some(self.base_typeface(&key.base, font)?.typeface);
        }
        if let Some(typeface) = self.typefaces.get(key) {
            return Some(typeface.clone());
        }

        let BaseTypeface {
            typeface,
            collection_index,
        } = self.base_typeface(&key.base, font)?;
        let axes = typeface.variation_design_parameters().unwrap_or_default();
        if axes.is_empty() {
            self.typefaces.insert(key.clone(), typeface.clone());
            return Some(typeface);
        }

        let coordinates: Vec<sk::font_arguments::variation_position::Coordinate> = axes
            .iter()
            .zip(key.normalized_coords.iter())
            .map(
                |(axis, &normalized_coord)| sk::font_arguments::variation_position::Coordinate {
                    axis: axis.tag,
                    value: denormalize_variation_coord(normalized_coord, axis),
                },
            )
            .filter(|coord| coord.value != 0.0)
            .collect();

        if coordinates.is_empty() {
            self.typefaces.insert(key.clone(), typeface.clone());
            return Some(typeface);
        }

        // DirectWrite only applies variations when the clone selects the loaded face.
        // On Apple, a face extracted from a collection was loaded at index zero.
        let mut arguments = sk::FontArguments::new();
        arguments.set_collection_index(usize::try_from(collection_index).ok()?);
        let arguments =
            arguments.set_variation_design_position(sk::font_arguments::VariationPosition {
                coordinates: &coordinates,
            });
        let typeface = typeface.clone_with_arguments(&arguments)?;
        self.typefaces.insert(key.clone(), typeface.clone());
        Some(typeface)
    }

    fn base_typeface(
        &mut self,
        key: &BaseTypefaceKey,
        font: &peniko::FontData,
    ) -> Option<BaseTypeface> {
        if let Some(typeface) = self.base_typefaces.get(key) {
            return Some(typeface.clone());
        }

        let extracted_font = extracted_font_data(self, key, font)?;
        let font_bytes = extracted_font.data.as_ref();
        let font_index = extracted_font.index;
        let typeface = self
            .font_mgr
            .new_from_data(sk::Data::new_copy(font_bytes), font_index)?;
        let base = BaseTypeface {
            typeface,
            collection_index: font_index,
        };
        self.base_typefaces.insert(key.clone(), base.clone());
        Some(base)
    }

    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize, usize) {
        (
            self.base_typefaces.len(),
            self.typefaces.len(),
            self.fonts.len(),
        )
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn extracted_font_data(
    cache: &mut FontCache,
    key: &BaseTypefaceKey,
    font: &peniko::FontData,
) -> Option<peniko::FontData> {
    use peniko::Blob;
    use std::sync::Arc;

    if let Some(collection) = oaty::Collection::new(font.data.data()) {
        cache
            .extracted_font_data
            .entry(key.clone())
            .or_insert_with(|| {
                let data = collection
                    .get_font(font.index)
                    .and_then(|font| font.copy_data())
                    .unwrap_or_default();
                peniko::FontData::new(Blob::new(Arc::new(data)), 0)
            });
        if let Some(extracted) = cache.extracted_font_data.get(key) {
            return Some(extracted.clone());
        }
    }

    Some(font.clone())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn extracted_font_data(
    _: &mut FontCache,
    _: &BaseTypefaceKey,
    font: &peniko::FontData,
) -> Option<peniko::FontData> {
    Some(font.clone())
}

fn skia_font_from_glyph_run(
    font_cache: Option<&SkiaFontCache>,
    glyph_run: &GlyphRunRef<'_>,
) -> Option<sk::Font> {
    match font_cache {
        Some(font_cache) => font_cache.borrow_mut().font_from_glyph_run(glyph_run),
        None => FontCache::new().font_from_glyph_run(glyph_run),
    }
}

pub(super) fn draw_glyph_run(
    canvas: &sk::Canvas,
    image_cache: Option<&Rc<RefCell<ImageCache>>>,
    font_cache: Option<&SkiaFontCache>,
    glyph_run: GlyphRunRef<'_>,
    glyphs: &mut dyn Iterator<Item = record::Glyph>,
) -> Result<(), Error> {
    let Some(mut font) = skia_font_from_glyph_run(font_cache, &glyph_run) else {
        return Err(Error::InvalidFontData);
    };
    let glyph_transform = glyph_run.glyph_transform.unwrap_or(Affine::IDENTITY);
    if !glyph_transform.is_finite() {
        return Err(Error::UnsupportedGlyphTransform);
    }
    if glyph_transform.determinant() == 0.0 {
        return Ok(());
    }

    set_matrix(canvas, glyph_run.transform);

    if glyph_run.brush.as_raster().is_none() {
        return Err(Error::UnsupportedExternalImage);
    }
    let Some(mut sk_paint) = brush_to_paint(
        glyph_run.brush,
        glyph_run.composite.alpha,
        glyph_run.brush_transform.unwrap_or(Affine::IDENTITY),
        image_cache,
    ) else {
        return Err(Error::Internal("invalid image brush"));
    };
    sk_paint.set_blend_mode(map_blend_mode(&glyph_run.composite.blend));

    match glyph_run.style {
        peniko::Style::Fill(_) => {
            sk_paint.set_style(sk::PaintStyle::Fill);
        }
        peniko::Style::Stroke(stroke) => apply_stroke_style(&mut sk_paint, stroke),
    }

    let mut glyph_ids = Vec::new();
    let mut positions = Vec::new();
    for glyph in glyphs {
        let Ok(glyph_id) = sk::GlyphId::try_from(glyph.id) else {
            return Err(Error::InvalidGlyphId);
        };
        glyph_ids.push(glyph_id);
        positions.push(sk::Point::new(glyph.x, glyph.y));
    }

    font.set_subpixel(true);
    if glyph_run.font_embolden != kurbo::Vec2::ZERO {
        for (&id, position) in glyph_ids.iter().zip(&positions) {
            if let Some(path) = font.get_path(id) {
                let path = skia_outline_to_bez(&path);
                let mut path = kurbo::expand_path(
                    &path,
                    kurbo::Diagonal2::new(glyph_run.font_embolden.x, glyph_run.font_embolden.y),
                    kurbo::Join::Miter,
                    4.0,
                    0.1,
                );
                path.apply_affine(
                    Affine::translate((f64::from(position.x), f64::from(position.y)))
                        * glyph_transform,
                );
                if let Some(path) = bez_to_sk_path(&path) {
                    let path = match glyph_run.style {
                        peniko::Style::Fill(rule) => path_with_fill_rule(&path, *rule),
                        peniko::Style::Stroke(_) => path,
                    };
                    canvas.draw_path(&path, &sk_paint);
                }
            } else {
                // Bitmap and color glyphs retain native rendering.
                draw_native_glyphs(
                    canvas,
                    font.clone(),
                    &[id],
                    &mut [*position],
                    &sk_paint,
                    glyph_run.transform,
                    glyph_transform,
                );
            }
        }
        return Ok(());
    }
    draw_native_glyphs(
        canvas,
        font,
        &glyph_ids,
        &mut positions,
        &sk_paint,
        glyph_run.transform,
        glyph_transform,
    );
    Ok(())
}

fn draw_native_glyphs(
    canvas: &sk::Canvas,
    mut font: sk::Font,
    glyph_ids: &[sk::GlyphId],
    positions: &mut [sk::Point],
    paint: &sk::Paint,
    run_transform: Affine,
    glyph_transform: Affine,
) {
    let [a, b, c, d, x, y] = glyph_transform.as_coeffs();
    let origin = sk::Point::new(0.0, 0.0);
    if b == 0.0 && d > 0.0 {
        // A font can express positive vertical scale, horizontal scale and X skew.
        if a != 1.0 || c != 0.0 || d != 1.0 {
            font.set_size(f64_to_f32(f64::from(font.size()) * d))
                .set_scale_x(f64_to_f32(a / d))
                .set_skew_x(f64_to_f32(c / d));
        }
        if x != 0.0 || y != 0.0 {
            for position in positions.iter_mut() {
                position.x = f64_to_f32(f64::from(position.x) + x);
                position.y = f64_to_f32(f64::from(position.y) + y);
            }
        }
        canvas.draw_glyphs_at(glyph_ids, &*positions, origin, &font, paint);
        return;
    }

    let mut glyph_paint = paint.clone();
    let shader = paint.shader();
    for (&id, position) in glyph_ids.iter().zip(positions) {
        let glyph_to_run =
            Affine::translate((f64::from(position.x), f64::from(position.y))) * glyph_transform;
        // Transform the outline before stroking it so the stroke width stays in run space.
        if paint.style() == sk::PaintStyle::Stroke
            && let Some(path) = font.get_path(id)
        {
            set_matrix(canvas, run_transform);
            canvas.draw_path(&path.with_transform(&affine_to_matrix(glyph_to_run)), paint);
            continue;
        }
        set_matrix(canvas, run_transform * glyph_to_run);
        if let Some(shader) = &shader {
            // Cancel the glyph-local matrix for the shader so the brush stays in run space.
            glyph_paint
                .set_shader(shader.with_local_matrix(&affine_to_matrix(glyph_to_run.inverse())));
        }
        canvas.draw_glyphs_at(
            &[id],
            core::slice::from_ref(&origin),
            origin,
            &font,
            &glyph_paint,
        );
    }
    set_matrix(canvas, run_transform);
}

fn skia_outline_to_bez(path: &sk::Path) -> kurbo::BezPath {
    let point = |p: sk::Point| kurbo::Point::new(f64::from(p.x), f64::from(p.y));
    let mut result = kurbo::BezPath::new();
    let mut iter = sk::path::Iter::new(path, false);
    while let Some((verb, points)) = iter.next() {
        match verb {
            sk::path::Verb::Move => result.move_to(point(points[0])),
            sk::path::Verb::Line => result.line_to(point(points[1])),
            sk::path::Verb::Quad => result.quad_to(point(points[1]), point(points[2])),
            sk::path::Verb::Cubic => {
                result.curve_to(point(points[1]), point(points[2]), point(points[3]));
            }
            sk::path::Verb::Conic => {
                // Font outlines normally contain polynomial curves. Retain conics
                // too, using Skia's bounded subdivision into quadratic segments.
                let mut quads = [sk::Point::new(0.0, 0.0); 65];
                let count = sk::Path::convert_conic_to_quads(
                    points[0],
                    points[1],
                    points[2],
                    iter.conic_weight().expect("conic verb has a weight"),
                    &mut quads,
                    5,
                )
                .expect("storage covers 32 quadratics");
                for i in 0..count {
                    result.quad_to(point(quads[2 * i + 1]), point(quads[2 * i + 2]));
                }
            }
            sk::path::Verb::Close => result.close_path(),
            sk::path::Verb::Done => break,
        }
    }
    result
}
