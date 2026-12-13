// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Lower `usvg` trees into a crate-local render plan.

mod filter;

use hashbrown::HashMap;

use imaging::{
    Brush, Filter, MaskColorSpace, MaskMode, Pattern,
    filter::{
        FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind,
    },
};
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Shape as _, Stroke};
use peniko::{
    BlendMode, Blob, ColorStop, Compose, Extend, Fill, Gradient, ImageAlphaType, ImageBrush,
    ImageData, ImageFormat, ImageQuality, InterpolationAlphaSpace, Mix, color::ColorSpaceTag,
};
use usvg::{Node, PaintOrder};

use crate::{
    RenderOptions,
    diagnostics::{RenderReport, UnsupportedFeatureKind},
    plan::{
        PlanAppliedMask, PlanClip, PlanFill, PlanFilterChain, PlanFilterStep, PlanGroup, PlanImage,
        PlanMask, PlanMaskId, PlanNode, PlanStroke,
    },
};

pub(crate) fn lower_tree(tree: &usvg::Tree, options: &RenderOptions) -> crate::plan::RenderPlan {
    lower_root(tree.root(), options.transform)
}

fn lower_root(root: &usvg::Group, transform: Affine) -> crate::plan::RenderPlan {
    let mut cx = LowerCx {
        masks: Vec::new(),
        lowered_masks: HashMap::new(),
        patterns: HashMap::new(),
        report: RenderReport::default(),
    };
    let nodes = cx.lower_group(root, transform);
    crate::plan::RenderPlan {
        masks: cx.masks,
        nodes,
        report: cx.report,
    }
}

struct LowerCx {
    masks: Vec<PlanMask>,
    lowered_masks: HashMap<usize, PlanMaskId>,
    patterns: HashMap<*const usvg::Pattern, Pattern>,
    report: RenderReport,
}

impl LowerCx {
    fn lower_group(&mut self, group: &usvg::Group, root_transform: Affine) -> Vec<PlanNode> {
        let transform = root_transform * convert_transform(group.abs_transform());
        let filters = self.lower_filters(group);
        let clips = group
            .clip_path()
            .and_then(|clip_path| self.lower_clip_path_chain(clip_path, transform, group.id()))
            .unwrap_or_default();
        let mask = group.mask().map(|mask| PlanAppliedMask {
            mask: self.lower_mask(mask),
            transform,
        });

        let mut children = Vec::new();
        for child in group.children() {
            children.extend(self.lower_node(child, root_transform));
        }
        if let Some(chain) = filters {
            children = vec![PlanNode::Filtered {
                chain,
                transform,
                children,
            }];
        }

        let composite =
            imaging::Composite::new(map_blend_mode(group.blend_mode()), group.opacity().get());
        let needs_group = group.isolate()
            || composite != imaging::Composite::default()
            || !clips.is_empty()
            || mask.is_some();
        if needs_group {
            vec![PlanNode::Group(PlanGroup {
                clips,
                mask,
                composite,
                children,
            })]
        } else {
            children
        }
    }

    fn lower_filters(&mut self, group: &usvg::Group) -> Option<PlanFilterChain> {
        if group.filters().is_empty() {
            return None;
        }
        let chain = filter::lower_graphs(group)
            .map(|graphs| lower_linear_filters(&graphs).unwrap_or(PlanFilterChain::Graphs(graphs)));
        if chain.is_none() {
            self.unsupported(UnsupportedFeatureKind::Filter, group.id());
        }
        chain
    }

    fn lower_node(&mut self, node: &Node, root_transform: Affine) -> Vec<PlanNode> {
        match node {
            Node::Group(group) => self.lower_group(group, root_transform),
            Node::Path(path) => self.lower_path(path, root_transform),
            Node::Image(image) => self.lower_image(image, root_transform),
            Node::Text(text) => self.lower_group(text.flattened(), root_transform),
        }
    }

    fn lower_path(&mut self, path: &usvg::Path, root_transform: Affine) -> Vec<PlanNode> {
        if !path.is_visible() {
            return Vec::new();
        }

        let geometry = convert_path(path.data());
        let transform = root_transform * convert_transform(path.abs_transform());
        let mut nodes = Vec::new();

        let anti_aliasing = if path.rendering_mode().use_shape_antialiasing() {
            imaging::AntiAliasing::Enabled
        } else {
            imaging::AntiAliasing::Disabled
        };
        let fill = |this: &mut Self| {
            this.lower_fill(path.fill(), &geometry, transform, path.id(), anti_aliasing)
                .map(PlanNode::Fill)
        };
        let stroke = |this: &mut Self| {
            this.lower_stroke(
                path.stroke(),
                &geometry,
                transform,
                path.id(),
                anti_aliasing,
            )
            .map(PlanNode::Stroke)
        };
        match path.paint_order() {
            PaintOrder::FillAndStroke => {
                nodes.extend(fill(self));
                nodes.extend(stroke(self));
            }
            PaintOrder::StrokeAndFill => {
                nodes.extend(stroke(self));
                nodes.extend(fill(self));
            }
        }
        nodes
    }

    fn lower_fill(
        &mut self,
        fill: Option<&usvg::Fill>,
        geometry: &BezPath,
        transform: Affine,
        node_id: &str,
        anti_aliasing: imaging::AntiAliasing,
    ) -> Option<PlanFill> {
        let fill = fill?;
        let (brush, brush_transform) =
            self.lower_brush(fill.paint(), fill.opacity().get(), node_id)?;
        Some(PlanFill {
            path: geometry.clone(),
            transform,
            fill_rule: match fill.rule() {
                usvg::FillRule::NonZero => Fill::NonZero,
                usvg::FillRule::EvenOdd => Fill::EvenOdd,
            },
            alpha: if matches!(brush, Brush::Pattern(_)) {
                fill.opacity().get()
            } else {
                1.
            },
            brush,
            brush_transform,
            anti_aliasing,
        })
    }

    fn lower_stroke(
        &mut self,
        stroke: Option<&usvg::Stroke>,
        geometry: &BezPath,
        transform: Affine,
        node_id: &str,
        anti_aliasing: imaging::AntiAliasing,
    ) -> Option<PlanStroke> {
        let stroke = stroke?;
        let (brush, brush_transform) =
            self.lower_brush(stroke.paint(), stroke.opacity().get(), node_id)?;
        Some(PlanStroke {
            path: geometry.clone(),
            transform,
            stroke: convert_stroke(stroke),
            alpha: if matches!(brush, Brush::Pattern(_)) {
                stroke.opacity().get()
            } else {
                1.
            },
            brush,
            brush_transform,
            anti_aliasing,
        })
    }

    fn lower_brush(
        &mut self,
        paint: &usvg::Paint,
        opacity: f32,
        node_id: &str,
    ) -> Option<(Brush, Option<Affine>)> {
        match paint {
            usvg::Paint::Color(color) => Some((Brush::Solid(convert_color(*color, opacity)), None)),
            usvg::Paint::LinearGradient(gradient) => Some((
                Brush::Gradient(convert_linear_gradient(gradient).multiply_alpha(opacity)),
                affine_if_non_identity(gradient.transform()),
            )),
            usvg::Paint::RadialGradient(gradient) => Some((
                Brush::Gradient(convert_radial_gradient(gradient).multiply_alpha(opacity)),
                affine_if_non_identity(gradient.transform()),
            )),
            usvg::Paint::Pattern(source) => {
                let rect = convert_rect(source.rect());
                let key = std::sync::Arc::as_ptr(source);
                let pattern = if let Some(tile) = self.patterns.get(&key) {
                    tile.clone()
                } else {
                    let before = self.report.unsupported_features.len();
                    let nodes = self.lower_group(source.root(), Affine::IDENTITY);
                    if self.report.unsupported_features.len() != before {
                        self.unsupported(UnsupportedFeatureKind::PatternPaint, node_id);
                        return None;
                    }
                    // usvg resolves content units and the view box relative to the tile origin.
                    let scene = crate::emit::record_tile(&self.masks, &nodes);
                    let tile =
                        Pattern::new(scene, Rect::from_origin_size(Point::ZERO, rect.size()));
                    self.patterns.insert(key, tile.clone());
                    tile
                };
                let placement = convert_transform(source.transform())
                    * Affine::translate(rect.origin().to_vec2());
                Some((Brush::Pattern(pattern), Some(placement)))
            }
        }
    }

    fn lower_image(&mut self, image: &usvg::Image, root_transform: Affine) -> Vec<PlanNode> {
        if !image.is_visible() {
            return Vec::new();
        }
        match image.kind() {
            usvg::ImageKind::SVG(tree) => self.lower_group(
                tree.root(),
                root_transform * convert_transform(image.abs_transform()),
            ),
            usvg::ImageKind::PNG(data) => self.lower_raster_image(
                data.as_slice(),
                image.rendering_mode(),
                root_transform * convert_transform(image.abs_transform()),
                image.id(),
                decode_png,
            ),
            usvg::ImageKind::JPEG(data) => self.lower_raster_image(
                data.as_slice(),
                image.rendering_mode(),
                root_transform * convert_transform(image.abs_transform()),
                image.id(),
                decode_jpeg,
            ),
            usvg::ImageKind::GIF(data) => self.lower_raster_image(
                data.as_slice(),
                image.rendering_mode(),
                root_transform * convert_transform(image.abs_transform()),
                image.id(),
                decode_gif,
            ),
            usvg::ImageKind::WEBP(data) => self.lower_raster_image(
                data.as_slice(),
                image.rendering_mode(),
                root_transform * convert_transform(image.abs_transform()),
                image.id(),
                decode_webp,
            ),
        }
    }

    fn lower_raster_image(
        &mut self,
        data: &[u8],
        rendering_mode: usvg::ImageRendering,
        transform: Affine,
        node_id: &str,
        decode: fn(&[u8]) -> Option<ImageData>,
    ) -> Vec<PlanNode> {
        let Some(image) = decode(data) else {
            self.unsupported(UnsupportedFeatureKind::Image, node_id);
            return Vec::new();
        };
        let image = PlanImage {
            image: with_rendering_quality(ImageBrush::new(image), rendering_mode),
            transform,
        };
        vec![PlanNode::Image(image)]
    }

    fn lower_clip_path_chain(
        &mut self,
        clip_path: &usvg::ClipPath,
        transform: Affine,
        node_id: &str,
    ) -> Option<Vec<PlanClip>> {
        let mut clips = if let Some(parent) = clip_path.clip_path() {
            self.lower_clip_path_chain(parent, transform, node_id)?
        } else {
            Vec::new()
        };
        clips.push(self.lower_single_clip_path(clip_path, transform, node_id)?);
        Some(clips)
    }

    fn lower_single_clip_path(
        &mut self,
        clip_path: &usvg::ClipPath,
        transform: Affine,
        node_id: &str,
    ) -> Option<PlanClip> {
        let nodes = self.lower_clip_group(
            clip_path.root(),
            convert_transform(clip_path.transform()),
            node_id,
        )?;
        // Keep the ordinary single-path case as a geometric clip. Multiple children must
        // be filled independently: concatenating their paths can cancel overlapping coverage.
        if nodes.len() == 1
            && let PlanNode::Fill(fill) = &nodes[0]
        {
            let mut path = fill.path.clone();
            path.apply_affine(transform * fill.transform);
            return Some(PlanClip::Path {
                path,
                fill_rule: fill.fill_rule,
            });
        }
        Some(PlanClip::Mask(PlanAppliedMask {
            mask: self.store_mask(MaskMode::Alpha, nodes),
            transform,
        }))
    }

    fn lower_mask_region(mask: &usvg::Mask) -> PlanClip {
        PlanClip::Path {
            path: convert_rect(mask.rect()).to_path(0.1),
            fill_rule: Fill::NonZero,
        }
    }

    fn lower_mask(&mut self, mask: &usvg::Mask) -> PlanMaskId {
        let key = (mask as *const usvg::Mask) as usize;
        if let Some(mask_id) = self.lowered_masks.get(&key).copied() {
            return mask_id;
        }

        // Definitions stay in mask-local coordinates and can be placed by multiple groups.
        // Finish dependencies before assigning an ID so nested definitions cannot share a slot.
        let children = self.lower_group(mask.root(), Affine::IDENTITY);
        let linked = mask.mask().map(|linked| PlanAppliedMask {
            mask: self.lower_mask(linked),
            transform: Affine::IDENTITY,
        });
        let nodes = vec![PlanNode::Group(PlanGroup {
            clips: vec![Self::lower_mask_region(mask)],
            mask: linked,
            composite: imaging::Composite::default(),
            children,
        })];
        let mode = match mask.kind() {
            usvg::MaskType::Alpha => MaskMode::Alpha,
            usvg::MaskType::Luminance => MaskMode::Luminance {
                color_space: match mask.color_interpolation() {
                    usvg::ColorInterpolation::SRGB => MaskColorSpace::Srgb,
                    usvg::ColorInterpolation::LinearRGB => MaskColorSpace::LinearSrgb,
                },
            },
        };
        let mask_id = self.store_mask(mode, nodes);
        self.lowered_masks.insert(key, mask_id);
        mask_id
    }

    fn store_mask(&mut self, mode: MaskMode, nodes: Vec<PlanNode>) -> PlanMaskId {
        let id = PlanMaskId(self.masks.len());
        self.masks.push(PlanMask { mode, nodes });
        id
    }

    fn lower_clip_group(
        &mut self,
        group: &usvg::Group,
        transform: Affine,
        node_id: &str,
    ) -> Option<Vec<PlanNode>> {
        if group.mask().is_some() || !group.filters().is_empty() {
            self.unsupported(UnsupportedFeatureKind::ClipPath, node_id);
            return None;
        }

        let transform = transform * convert_transform(group.transform());
        let mut children = Vec::new();
        for child in group.children() {
            children.extend(self.lower_clip_node(child, transform, node_id)?);
        }
        if let Some(clip) = group.clip_path() {
            Some(vec![PlanNode::Group(PlanGroup {
                clips: self.lower_clip_path_chain(clip, transform, node_id)?,
                mask: None,
                composite: imaging::Composite::default(),
                children,
            })])
        } else {
            Some(children)
        }
    }

    fn lower_clip_node(
        &mut self,
        node: &Node,
        transform: Affine,
        node_id: &str,
    ) -> Option<Vec<PlanNode>> {
        match node {
            Node::Path(path) => {
                if !path.is_visible() {
                    return Some(Vec::new());
                }
                let node_fill_rule = path
                    .fill()
                    .map(|fill| match fill.rule() {
                        usvg::FillRule::NonZero => Fill::NonZero,
                        usvg::FillRule::EvenOdd => Fill::EvenOdd,
                    })
                    .unwrap_or(Fill::NonZero);
                Some(vec![PlanNode::Fill(PlanFill {
                    path: convert_path(path.data()),
                    transform,
                    fill_rule: node_fill_rule,
                    brush: Brush::Solid(peniko::Color::WHITE),
                    alpha: 1.,
                    brush_transform: None,
                    anti_aliasing: imaging::AntiAliasing::Enabled,
                })])
            }
            Node::Text(text) => self.lower_clip_group(text.flattened(), transform, node_id),
            Node::Group(group) => self.lower_clip_group(group, transform, node_id),
            Node::Image(_) => {
                self.unsupported(UnsupportedFeatureKind::ClipPath, node_id);
                None
            }
        }
    }

    fn unsupported(&mut self, kind: UnsupportedFeatureKind, node_id: &str) {
        self.report.push(
            kind,
            if node_id.is_empty() {
                None
            } else {
                Some(node_id)
            },
        );
    }
}

fn lower_linear_filters(graphs: &[FilterGraph]) -> Option<PlanFilterChain> {
    let source_region = graphs.first()?.region;
    let mut steps: Vec<PlanFilterStep> = Vec::new();
    for graph in graphs {
        // Each filter sees the previous filter's output cropped to its region.
        if let Some(step) = steps.last_mut() {
            step.output_region = step.output_region.intersect(graph.region);
        }
        let mut previous = FilterInput::SourceGraphic;
        for (index, primitive) in graph.primitives.iter().enumerate() {
            let effect = lower_linear_primitive(primitive, previous)?;
            steps.push(PlanFilterStep {
                effect,
                output_region: primitive.subregion.unwrap_or(graph.region),
            });
            previous = FilterInput::Result(FilterId(index));
        }
    }
    Some(PlanFilterChain::Linear {
        source_region,
        steps,
    })
}

fn lower_linear_primitive(primitive: &FilterPrimitive, previous: FilterInput) -> Option<Filter> {
    let srgb = primitive.color_space == FilterColorSpace::Srgb;
    Some(match primitive.kind {
        FilterPrimitiveKind::Flood { color } => Filter::flood(color),
        FilterPrimitiveKind::Offset { input, offset } if input == previous => {
            Filter::offset(offset.x, offset.y)
        }
        FilterPrimitiveKind::GaussianBlur {
            edge_mode: imaging::filter::EdgeMode::None,
            input,
            std_deviation,
        } if srgb && input == previous => Filter::blur_xy(std_deviation.x, std_deviation.y),
        FilterPrimitiveKind::DropShadow {
            input,
            offset,
            std_deviation,
            color,
        } if srgb && input == previous => Filter::DropShadow {
            dx: offset.x,
            dy: offset.y,
            std_deviation_x: std_deviation.x,
            std_deviation_y: std_deviation.y,
            color,
        },
        _ => return None,
    })
}

fn convert_rect(rect: usvg::NonZeroRect) -> Rect {
    Rect::new(
        f64::from(rect.left()),
        f64::from(rect.top()),
        f64::from(rect.right()),
        f64::from(rect.bottom()),
    )
}

fn convert_path(path: &usvg::tiny_skia_path::Path) -> BezPath {
    let mut bez = BezPath::new();
    for segment in path.segments() {
        match segment {
            usvg::tiny_skia_path::PathSegment::MoveTo(point) => {
                bez.move_to(Point::new(f64::from(point.x), f64::from(point.y)));
            }
            usvg::tiny_skia_path::PathSegment::LineTo(point) => {
                bez.line_to(Point::new(f64::from(point.x), f64::from(point.y)));
            }
            usvg::tiny_skia_path::PathSegment::QuadTo(p1, p2) => {
                bez.quad_to(
                    Point::new(f64::from(p1.x), f64::from(p1.y)),
                    Point::new(f64::from(p2.x), f64::from(p2.y)),
                );
            }
            usvg::tiny_skia_path::PathSegment::CubicTo(p1, p2, p3) => {
                bez.curve_to(
                    Point::new(f64::from(p1.x), f64::from(p1.y)),
                    Point::new(f64::from(p2.x), f64::from(p2.y)),
                    Point::new(f64::from(p3.x), f64::from(p3.y)),
                );
            }
            usvg::tiny_skia_path::PathSegment::Close => bez.close_path(),
        }
    }
    bez
}

fn convert_transform(transform: usvg::Transform) -> Affine {
    Affine::new([
        f64::from(transform.sx),
        f64::from(transform.ky),
        f64::from(transform.kx),
        f64::from(transform.sy),
        f64::from(transform.tx),
        f64::from(transform.ty),
    ])
}

fn affine_if_non_identity(transform: usvg::Transform) -> Option<Affine> {
    (!transform.is_identity()).then(|| convert_transform(transform))
}

fn convert_color(color: usvg::Color, opacity: f32) -> peniko::Color {
    let alpha = opacity_to_u8(opacity);
    peniko::Color::from_rgba8(color.red, color.green, color.blue, alpha)
}

fn with_rendering_quality(image: ImageBrush, rendering_mode: usvg::ImageRendering) -> ImageBrush {
    let quality = match rendering_mode {
        usvg::ImageRendering::OptimizeSpeed
        | usvg::ImageRendering::CrispEdges
        | usvg::ImageRendering::Pixelated => ImageQuality::Low,
        usvg::ImageRendering::OptimizeQuality | usvg::ImageRendering::HighQuality => {
            ImageQuality::High
        }
        usvg::ImageRendering::Smooth => ImageQuality::Medium,
    };
    image.with_quality(quality)
}

fn decode_png(data: &[u8]) -> Option<ImageData> {
    decode_image(data, image::ImageFormat::Png)
}

fn decode_jpeg(data: &[u8]) -> Option<ImageData> {
    decode_image(data, image::ImageFormat::Jpeg)
}

fn decode_gif(data: &[u8]) -> Option<ImageData> {
    decode_image(data, image::ImageFormat::Gif)
}

fn decode_webp(data: &[u8]) -> Option<ImageData> {
    decode_image(data, image::ImageFormat::WebP)
}

fn decode_image(data: &[u8], format: image::ImageFormat) -> Option<ImageData> {
    let rgba = image::load_from_memory_with_format(data, format)
        .ok()?
        .into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(ImageData {
        data: Blob::from(rgba.into_raw()),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    })
}

fn convert_linear_gradient(gradient: &usvg::LinearGradient) -> Gradient {
    let stops = convert_stops(gradient.stops());
    Gradient::new_linear(
        (gradient.x1(), gradient.y1()),
        (gradient.x2(), gradient.y2()),
    )
    .with_extend(convert_extend(gradient.spread_method()))
    .with_interpolation_cs(gradient_color_space(gradient.color_interpolation()))
    .with_interpolation_alpha_space(InterpolationAlphaSpace::Unpremultiplied)
    .with_stops(stops.as_slice())
}

fn convert_radial_gradient(gradient: &usvg::RadialGradient) -> Gradient {
    let stops = convert_stops(gradient.stops());
    Gradient::new_two_point_radial(
        (gradient.fx(), gradient.fy()),
        0.0,
        (gradient.cx(), gradient.cy()),
        gradient.r().get(),
    )
    .with_extend(convert_extend(gradient.spread_method()))
    .with_interpolation_cs(gradient_color_space(gradient.color_interpolation()))
    .with_interpolation_alpha_space(InterpolationAlphaSpace::Unpremultiplied)
    .with_stops(stops.as_slice())
}

fn gradient_color_space(interpolation: usvg::ColorInterpolation) -> ColorSpaceTag {
    match interpolation {
        usvg::ColorInterpolation::SRGB => ColorSpaceTag::Srgb,
        usvg::ColorInterpolation::LinearRGB => ColorSpaceTag::LinearSrgb,
    }
}

fn convert_stops(stops: &[usvg::Stop]) -> Vec<ColorStop> {
    stops
        .iter()
        .map(|stop| ColorStop {
            offset: stop.offset().get(),
            color: peniko::color::DynamicColor::from_alpha_color(peniko::Color::from_rgba8(
                stop.color().red,
                stop.color().green,
                stop.color().blue,
                opacity_to_u8(stop.opacity().get()),
            )),
        })
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    reason = "opacity is clamped to 0..=1 and scaled to 0..=255 before conversion"
)]
fn opacity_to_u8(opacity: f32) -> u8 {
    (opacity.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn convert_extend(spread: usvg::SpreadMethod) -> Extend {
    match spread {
        usvg::SpreadMethod::Pad => Extend::Pad,
        usvg::SpreadMethod::Reflect => Extend::Reflect,
        usvg::SpreadMethod::Repeat => Extend::Repeat,
    }
}

fn convert_stroke(stroke: &usvg::Stroke) -> Stroke {
    let mut result = Stroke::new(f64::from(stroke.width().get()))
        .with_join(match stroke.linejoin() {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter,
            usvg::LineJoin::Round => Join::Round,
            usvg::LineJoin::Bevel => Join::Bevel,
        })
        .with_miter_limit(f64::from(stroke.miterlimit().get()))
        .with_caps(match stroke.linecap() {
            usvg::LineCap::Butt => Cap::Butt,
            usvg::LineCap::Square => Cap::Square,
            usvg::LineCap::Round => Cap::Round,
        });
    if let Some(dashes) = stroke.dasharray() {
        result = result.with_dashes(
            f64::from(stroke.dashoffset()),
            dashes.iter().copied().map(f64::from),
        );
    }
    result
}

fn map_blend_mode(mode: usvg::BlendMode) -> BlendMode {
    match mode {
        usvg::BlendMode::Normal => BlendMode::default(),
        usvg::BlendMode::Multiply => BlendMode::from(Mix::Multiply),
        usvg::BlendMode::Screen => BlendMode::from(Mix::Screen),
        usvg::BlendMode::Overlay => BlendMode::from(Mix::Overlay),
        usvg::BlendMode::Darken => BlendMode::from(Mix::Darken),
        usvg::BlendMode::Lighten => BlendMode::from(Mix::Lighten),
        usvg::BlendMode::ColorDodge => BlendMode::from(Mix::ColorDodge),
        usvg::BlendMode::ColorBurn => BlendMode::from(Mix::ColorBurn),
        usvg::BlendMode::HardLight => BlendMode::from(Mix::HardLight),
        usvg::BlendMode::SoftLight => BlendMode::from(Mix::SoftLight),
        usvg::BlendMode::Difference => BlendMode::from(Mix::Difference),
        usvg::BlendMode::Exclusion => BlendMode::from(Mix::Exclusion),
        usvg::BlendMode::Hue => BlendMode::from(Mix::Hue),
        usvg::BlendMode::Saturation => BlendMode::from(Mix::Saturation),
        usvg::BlendMode::Color => BlendMode::from(Mix::Color),
        usvg::BlendMode::Luminosity => BlendMode::from(Mix::Luminosity),
        usvg::BlendMode::PlusLighter => BlendMode::from(Compose::PlusLighter),
    }
}
