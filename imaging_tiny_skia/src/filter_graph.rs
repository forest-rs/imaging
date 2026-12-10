// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Translate Imaging filter graphs and evaluate them on `TinySkia` surfaces.

mod convert;

use filtra::cpu::{BufferPool, PixmapMut};
use imaging::Composite;
use imaging::filter::FilterGraph;
use imaging::record::Scene;
use kurbo::{Affine, Point, Rect};
use tiny_skia::{FilterQuality, IntRect, PixmapPaint};

use crate::geometry::{affine_to_skia, f64_to_f32, rect_to_int_rect};
use crate::layers::{
    ClipPath, Layer, PendingGroupMask, rasterize_scene_pixmap, translate_clip_path,
};
use crate::pixels::LayerPixmap;
use crate::{Error, Result, TinySkiaRender};

pub(super) struct GraphGroup {
    pub(super) content: Scene,
    pub(super) depth: usize,
    pub(super) clip_depth: usize,
    pub(super) graph: FilterGraph,
    pub(super) transform: Affine,
    pub(super) composite: Composite,
    pub(super) clip: ClipPath,
    pub(super) mask: Option<PendingGroupMask>,
}

impl TinySkiaRender<'_, '_> {
    pub(super) fn finish_graph_group(&mut self, group: GraphGroup) -> Result<()> {
        if group.clip_depth != 0 {
            return Err(Error::UnsupportedFilter);
        }
        let region = group
            .transform
            .transform_rect_bbox(group.graph.region)
            .intersect(self.canvas_size().to_rect());
        if region.is_zero_area() {
            return Ok(());
        }
        let target = surface_bounds(region)?;

        // Filtra works in filter space with axis-aligned sampling. Keep an axis-aligned
        // device transform as-is, including fractional translations and reflections.
        let [a, b, c, d, _, _] = group.transform.as_coeffs();
        let sampling = if b == 0.0 && c == 0.0 {
            group.transform
        } else {
            Affine::scale_non_uniform(a.hypot(b), c.hypot(d))
        };
        if sampling.determinant() == 0.0 || group.transform.determinant() == 0.0 {
            return Ok(());
        }
        let bounds = surface_bounds(sampling.transform_rect_bbox(group.graph.region))?;
        let (width, height) = (bounds.width(), bounds.height());
        let pixels = u64::from(width) * u64::from(height);
        // Bound the CPU surface and Filtra scratch allocations before rendering.
        const PIXEL_BUDGET: u64 = 64 * 1024 * 1024;
        if pixels > PIXEL_BUDGET {
            return Err(Error::UnsupportedFilter);
        }
        let local = Affine::translate((-f64::from(bounds.x()), -f64::from(bounds.y()))) * sampling;
        let parent_origin = self.current_layer().origin;
        let origin = Point::new(f64::from(target.x()), f64::from(target.y()));
        let device_to_surface = local * group.transform.inverse();
        let surface_to_target =
            Affine::translate((-origin.x, -origin.y)) * group.transform * local.inverse();
        if ![local, device_to_surface, surface_to_target]
            .into_iter()
            .flat_map(Affine::as_coeffs)
            .all(|value| value.abs() <= f64::from(f32::MAX))
        {
            return Err(Error::UnsupportedFilter);
        }
        let filter = convert::graph(&group.graph).ok_or(Error::UnsupportedFilter)?;
        let [sx, _, _, sy, tx, ty] = local.as_coeffs().map(f64_to_f32);
        let transform = filtra::Transform::new(sx, sy, tx, ty);
        let plan = filtra::Plan::new(&filter, transform, width, height);
        if plan
            .buffer_size()
            .saturating_mul(plan.buffer_count() as u64)
            > PIXEL_BUDGET
        {
            return Err(Error::UnsupportedFilter);
        }
        let mut pixmap = rasterize_scene_pixmap(&group.content, width, height, device_to_surface)?;
        let mut pool = BufferPool::new(0);
        let mut image_error = None;
        plan.apply(
            PixmapMut::from_data(pixmap.data_mut(), width, height),
            &mut pool,
            |scene, _subregion, rect, data| {
                if image_error.is_some() {
                    return;
                }
                // Imaging retains the image in filter-local coordinates, including its
                // placement. Only the callback's destination origin needs subtracting.
                let transform =
                    Affine::translate((-f64::from(rect.x0), -f64::from(rect.y0))) * local;
                match rasterize_scene_pixmap(scene, rect.width(), rect.height(), transform) {
                    Ok(image) => data.copy_from_slice(image.data()),
                    Err(error) => image_error = Some(error),
                }
            },
        );
        if let Some(error) = image_error {
            return Err(error);
        }

        let mut child = Layer::new_root(target.width(), target.height())?;
        if let LayerPixmap::Owned(target) = &mut child.pixmap {
            let paint = PixmapPaint {
                quality: FilterQuality::Bilinear,
                ..PixmapPaint::default()
            };
            target.draw_pixmap(
                0,
                0,
                pixmap.as_ref(),
                &paint,
                affine_to_skia(surface_to_target),
                None,
            );
        }
        child.origin = origin;
        child.draw_bounds = Some(region);
        child.blend_mode = group.composite.blend;
        child.alpha = group.composite.alpha;
        child.group_mask = group.mask;
        child.deferred_group_clip = Some(translate_clip_path(
            &group.clip,
            parent_origin.x - origin.x,
            parent_origin.y - origin.y,
        ));
        self.finish_popped_group(child);
        Ok(())
    }
}

fn surface_bounds(rect: Rect) -> Result<IntRect> {
    let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
    if [
        rect.x0.floor(),
        rect.y0.floor(),
        rect.x1.ceil(),
        rect.y1.ceil(),
    ]
    .into_iter()
    .all(|value| range.contains(&value))
        && rect.width() < f64::from(i32::MAX - 2)
        && rect.height() < f64::from(i32::MAX - 2)
    {
        rect_to_int_rect(rect).ok_or(Error::UnsupportedFilter)
    } else {
        Err(Error::UnsupportedFilter)
    }
}
