// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use skia_safe as sk;

use super::brushes::{color_to_sk_color, color_to_sk_color4f, map_blend_mode};
use super::geometry::{affine_to_matrix, f64_to_f32, set_matrix};
use crate::{Error, filter_graph};
use imaging::filter::FilterEffectsRef;
use imaging::{BlurredRoundedRect, Filter};
use kurbo::Affine;

fn build_filter_chain(filters: &[Filter]) -> Option<sk::ImageFilter> {
    use sk::image_filters;

    let mut current: Option<sk::ImageFilter> = None;
    for f in filters {
        current = Some(match *f {
            Filter::Flood { color } => {
                let shader = sk::shaders::color(color_to_sk_color(color));
                // Leaf filter: ignores any existing input chain.
                image_filters::shader(shader, None)?
            }
            Filter::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => {
                let sigma = (f64_to_f32(std_deviation_x), f64_to_f32(std_deviation_y));
                if !sigma.0.is_finite() || !sigma.1.is_finite() {
                    return None;
                }
                let tile_mode = match edge_mode {
                    imaging::filter::EdgeMode::None => sk::TileMode::Decal,
                    imaging::filter::EdgeMode::Duplicate => sk::TileMode::Clamp,
                    imaging::filter::EdgeMode::Wrap => sk::TileMode::Repeat,
                };
                image_filters::blur(sigma, tile_mode, current, None)?
            }
            Filter::ColorMatrix { coefficients } => {
                let matrix = sk::color_filters::matrix_row_major(
                    &coefficients,
                    sk::color_filters::Clamp::Yes,
                );
                image_filters::color_filter(matrix, current, None)?
            }
            Filter::DropShadow {
                dx,
                dy,
                std_deviation_x,
                std_deviation_y,
                color,
            } => {
                let offset = (f64_to_f32(dx), f64_to_f32(dy));
                let sigma = (f64_to_f32(std_deviation_x), f64_to_f32(std_deviation_y));
                if ![offset.0, offset.1, sigma.0, sigma.1]
                    .into_iter()
                    .all(f32::is_finite)
                {
                    return None;
                }
                image_filters::drop_shadow(
                    offset,
                    sigma,
                    color_to_sk_color4f(color),
                    None,
                    current,
                    None,
                )?
            }
            Filter::Offset { dx, dy } => {
                let offset = (f64_to_f32(dx), f64_to_f32(dy));
                if !offset.0.is_finite() || !offset.1.is_finite() {
                    return None;
                }
                image_filters::offset(offset, current, None)?
            }
        });
    }
    current
}

#[derive(Debug)]
pub(super) struct GroupFilter {
    filter: sk::ImageFilter,
    transform: Affine,
    srgb: bool,
}

pub(super) fn build_group_filter(
    effects: FilterEffectsRef<'_>,
    transform: Affine,
    record_picture: &mut filter_graph::PictureRecorder<'_>,
) -> Result<Option<GroupFilter>, Error> {
    let filter = match effects {
        FilterEffectsRef::Chain(filters) => {
            return build_group_filter_chain(filters, transform, Error::UnsupportedFilter);
        }
        FilterEffectsRef::Graph(graph) => {
            let matrix = affine_to_matrix(transform);
            if !matrix.is_finite() || matrix.invert().is_none() {
                return Err(Error::UnsupportedFilter);
            }

            let filter = filter_graph::build(graph, record_picture)?;
            GroupFilter {
                filter,
                transform,
                srgb: true,
            }
        }
    };
    Ok(Some(filter))
}

pub(super) fn build_backdrop_filter(
    filters: &[Filter],
    transform: Affine,
) -> Result<Option<GroupFilter>, Error> {
    build_group_filter_chain(filters, transform, Error::UnsupportedBackdropFilter)
}

fn build_group_filter_chain(
    filters: &[Filter],
    transform: Affine,
    unsupported: Error,
) -> Result<Option<GroupFilter>, Error> {
    if filters.is_empty() {
        return Ok(None);
    }
    let (filter, transform) = build_transformed_filter_chain(filters, transform);
    Ok(Some(GroupFilter {
        filter: filter.ok_or(unsupported)?,
        transform,
        srgb: filters
            .iter()
            .any(|filter| matches!(filter, Filter::ColorMatrix { .. })),
    }))
}

pub(super) fn save_group_layer(
    canvas: &sk::Canvas,
    paint: &sk::Paint,
    backdrop: Option<&GroupFilter>,
    bounds: Option<&sk::Rect>,
) {
    let color_space = backdrop
        .filter(|filter| filter.srgb)
        .map(|_| sk::ColorSpace::new_srgb());
    let mut layer = sk::canvas::SaveLayerRec::default().paint(paint);
    if let Some(backdrop) = backdrop {
        set_matrix(canvas, backdrop.transform);
        layer = layer.backdrop(&backdrop.filter);
    } else {
        set_matrix(canvas, Affine::IDENTITY);
        if let Some(bounds) = bounds {
            layer = layer.bounds(bounds);
        }
    }
    if let Some(color_space) = color_space.as_ref() {
        layer = layer
            .color_space(color_space)
            .flags(sk::canvas::SaveLayerFlags::F16_COLOR_TYPE);
    }
    canvas.save_layer(&layer);
    set_matrix(canvas, Affine::IDENTITY);
}

pub(super) fn save_filter_layer(canvas: &sk::Canvas, filter: &GroupFilter) {
    set_matrix(canvas, filter.transform);
    let mut paint = sk::Paint::default();
    paint.set_image_filter(filter.filter.clone());
    let color_space = filter.srgb.then(sk::ColorSpace::new_srgb);
    let mut layer = sk::canvas::SaveLayerRec::default().paint(&paint);
    if let Some(color_space) = color_space.as_ref() {
        layer = layer
            .color_space(color_space)
            .flags(sk::canvas::SaveLayerFlags::F16_COLOR_TYPE);
    }
    canvas.save_layer(&layer);
    set_matrix(canvas, Affine::IDENTITY);
}

fn build_transformed_filter_chain(
    filters: &[Filter],
    transform: Affine,
) -> (Option<sk::ImageFilter>, Affine) {
    // Prefer device-space parameters, including for singular transforms that Skia's CTM
    // would otherwise treat as invisible. Preserve native affine kernels when needed.
    if let Some(filters) = filters
        .iter()
        .map(|filter| filter.in_device_space(transform))
        .collect::<Option<Vec<_>>>()
    {
        (build_filter_chain(&filters), Affine::IDENTITY)
    } else if !transform.is_finite() || transform.determinant() == 0.0 {
        (None, Affine::IDENTITY)
    } else {
        // Filter parameters use only the linear part. Check Skia's matrix range here,
        // at the native boundary, rather than constraining the shared geometry model.
        let transform = transform.with_translation(kurbo::Vec2::ZERO);
        if !transform
            .as_coeffs()
            .into_iter()
            .map(f64_to_f32)
            .all(f32::is_finite)
        {
            return (None, Affine::IDENTITY);
        }
        (build_filter_chain(filters), transform)
    }
}

pub(super) fn draw_blurred_rounded_rect(
    canvas: &sk::Canvas,
    draw: BlurredRoundedRect,
) -> Result<(), Error> {
    set_matrix(canvas, draw.transform);

    let mut paint = sk::Paint::default();
    paint.set_anti_alias(true);
    paint.set_style(sk::PaintStyle::Fill);
    let color = draw.color.multiply_alpha(draw.composite.alpha);
    let comps = color.components;
    paint.set_color4f(
        sk::Color4f::new(comps[0], comps[1], comps[2], comps[3]),
        None,
    );
    paint.set_blend_mode(map_blend_mode(&draw.composite.blend));
    let Some(mask_filter) =
        sk::MaskFilter::blur(sk::BlurStyle::Normal, f64_to_f32(draw.std_dev), Some(true))
    else {
        return Err(Error::Internal("create blur mask filter"));
    };
    paint.set_mask_filter(mask_filter);

    let rect = sk::Rect::new(
        f64_to_f32(draw.rect.x0),
        f64_to_f32(draw.rect.y0),
        f64_to_f32(draw.rect.x1),
        f64_to_f32(draw.rect.y1),
    );
    let rrect = sk::RRect::new_rect_xy(rect, f64_to_f32(draw.radius), f64_to_f32(draw.radius));
    canvas.draw_rrect(rrect, &paint);
    Ok(())
}
