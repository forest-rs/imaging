// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

// Portions of this file are derived from the Floem tiny-skia renderer,
// from the Floem project at https://github.com/lapce/floem, under the MIT license.

use super::filters::translate_rect;
use super::geometry::{rect_to_int_rect, round_to_i32};
use super::layers::{Layer, apply_alpha_mask_from_pixmap};
use kurbo::{Point, Rect};
use peniko::kurbo::Size;
use peniko::{BlendMode, Compose, Mix};
use tiny_skia::{FilterQuality, IntRect, Pixmap, PixmapPaint, PixmapRef, Transform};

pub(super) type TinyBlendMode = tiny_skia::BlendMode;

pub(super) enum BlendStrategy {
    /// Can be directly mapped to a tiny-skia blend mode
    SinglePass(TinyBlendMode),
    /// Requires multiple operations
    MultiPass {
        first_pass: TinyBlendMode,
        second_pass: TinyBlendMode,
    },
}

pub(super) fn determine_blend_strategy(peniko_mode: &BlendMode) -> BlendStrategy {
    match (peniko_mode.mix, peniko_mode.compose) {
        (Mix::Normal, compose) => BlendStrategy::SinglePass(compose_to_tiny_blend_mode(compose)),

        (mix, Compose::SrcOver) => BlendStrategy::SinglePass(mix_to_tiny_blend_mode(mix)),

        (mix, compose) => BlendStrategy::MultiPass {
            first_pass: compose_to_tiny_blend_mode(compose),
            second_pass: mix_to_tiny_blend_mode(mix),
        },
    }
}

fn compose_to_tiny_blend_mode(compose: Compose) -> TinyBlendMode {
    match compose {
        Compose::Clear => TinyBlendMode::Clear,
        Compose::Copy => TinyBlendMode::Source,
        Compose::Dest => TinyBlendMode::Destination,
        Compose::SrcOver => TinyBlendMode::SourceOver,
        Compose::DestOver => TinyBlendMode::DestinationOver,
        Compose::SrcIn => TinyBlendMode::SourceIn,
        Compose::DestIn => TinyBlendMode::DestinationIn,
        Compose::SrcOut => TinyBlendMode::SourceOut,
        Compose::DestOut => TinyBlendMode::DestinationOut,
        Compose::SrcAtop => TinyBlendMode::SourceAtop,
        Compose::DestAtop => TinyBlendMode::DestinationAtop,
        Compose::Xor => TinyBlendMode::Xor,
        Compose::Plus => TinyBlendMode::Plus,
        Compose::PlusLighter => TinyBlendMode::Plus, // ??
    }
}

fn mix_to_tiny_blend_mode(mix: Mix) -> TinyBlendMode {
    match mix {
        Mix::Normal => TinyBlendMode::SourceOver,
        Mix::Multiply => TinyBlendMode::Multiply,
        Mix::Screen => TinyBlendMode::Screen,
        Mix::Overlay => TinyBlendMode::Overlay,
        Mix::Darken => TinyBlendMode::Darken,
        Mix::Lighten => TinyBlendMode::Lighten,
        Mix::ColorDodge => TinyBlendMode::ColorDodge,
        Mix::ColorBurn => TinyBlendMode::ColorBurn,
        Mix::HardLight => TinyBlendMode::HardLight,
        Mix::SoftLight => TinyBlendMode::SoftLight,
        Mix::Difference => TinyBlendMode::Difference,
        Mix::Exclusion => TinyBlendMode::Exclusion,
        Mix::Hue => TinyBlendMode::Hue,
        Mix::Saturation => TinyBlendMode::Saturation,
        Mix::Color => TinyBlendMode::Color,
        Mix::Luminosity => TinyBlendMode::Luminosity,
    }
}

fn layer_composite_rect(layer: &Layer<'_>, parent: &Layer<'_>) -> Option<IntRect> {
    let mut rect = layer.draw_bounds?;
    if let Some(layer_clip) = layer.clip_in_root() {
        rect = rect.intersect(layer_clip);
    }
    if !layer.clip_applied_in_content
        && let Some(parent_clip) = parent.clip_in_root()
    {
        rect = rect.intersect(parent_clip);
    }

    // Cropping the source must also advance the destination. Constrain the root-space
    // rectangle here so converting it to local coordinates cannot silently crop it later.
    for surface in [layer, parent] {
        rect = rect.intersect(Rect::from_origin_size(
            surface.origin,
            Size::new(
                f64::from(surface.pixmap.width()),
                f64::from(surface.pixmap.height()),
            ),
        ));
    }

    if rect.is_zero_area() {
        return None;
    }

    rect_to_int_rect(rect)
}

pub(super) fn root_rect_to_local_int_rect(layer: &Layer<'_>, rect: IntRect) -> Option<IntRect> {
    let root_rect = Rect::new(
        f64::from(rect.x()),
        f64::from(rect.y()),
        f64::from(rect.x() + i32::try_from(rect.width()).expect("width fits i32")),
        f64::from(rect.y() + i32::try_from(rect.height()).expect("height fits i32")),
    );
    let local = translate_rect(root_rect, -layer.origin.x, -layer.origin.y).intersect(
        Rect::from_origin_size(
            Point::ZERO,
            Size::new(
                f64::from(layer.pixmap.width()),
                f64::from(layer.pixmap.height()),
            ),
        ),
    );
    rect_to_int_rect(local)
}

pub(super) fn draw_layer_pixmap(
    pixmap: &Pixmap,
    x: i32,
    y: i32,
    parent: &mut Layer<'_>,
    blend_mode: TinyBlendMode,
    alpha: f32,
    apply_parent_clip: bool,
) {
    parent.mark_drawn_local_rect(Rect::new(
        f64::from(x),
        f64::from(y),
        f64::from(x + i32::try_from(pixmap.width()).expect("pixmap width must fit in i32")),
        f64::from(y + i32::try_from(pixmap.height()).expect("pixmap height must fit in i32")),
    ));

    if alpha == 1.0
        && blend_mode == TinyBlendMode::SourceOver
        && parent.blit_pixmap_source_over(pixmap, x, y)
    {
        return;
    }

    let paint = PixmapPaint {
        opacity: alpha,
        blend_mode,
        quality: FilterQuality::Nearest,
    };
    let clip_mask = if apply_parent_clip {
        parent.materialize_simple_clip_mask();
        parent.clip.is_some().then_some(&parent.mask)
    } else {
        None
    };

    parent.pixmap.draw_pixmap(
        x,
        y,
        pixmap.as_ref(),
        &paint,
        Transform::identity(),
        clip_mask,
    );
}

fn draw_layer_region_at(
    parent: &mut Layer<'_>,
    pixmap: PixmapRef<'_>,
    src_rect: IntRect,
    x: i32,
    y: i32,
    blend_mode: TinyBlendMode,
    alpha: f32,
    apply_parent_clip: bool,
) {
    let Some(cropped) = pixmap.clone_rect(src_rect) else {
        return;
    };

    draw_layer_pixmap(&cropped, x, y, parent, blend_mode, alpha, apply_parent_clip);
}

fn apply_layer_multipass(
    layer: &Layer<'_>,
    parent: &mut Layer<'_>,
    layer_rect: IntRect,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    first_pass: TinyBlendMode,
    second_pass: TinyBlendMode,
) {
    let parent_rect = IntRect::from_xywh(x, y, width, height).expect("parent rect must be valid");
    let Some(original_parent) = parent.pixmap.clone_rect(parent_rect) else {
        return;
    };
    let Some(coverage) = layer.pixmap.clone_rect(layer_rect) else {
        return;
    };

    draw_layer_region_at(
        parent,
        layer.pixmap.as_ref(),
        layer_rect,
        x,
        y,
        first_pass,
        1.0,
        !layer.clip_applied_in_content,
    );

    let Some(mut intermediate) = parent.pixmap.clone_rect(parent_rect) else {
        return;
    };
    apply_alpha_mask_from_pixmap(&mut intermediate, coverage.as_ref());

    draw_layer_pixmap(
        &original_parent,
        x,
        y,
        parent,
        TinyBlendMode::Source,
        1.0,
        true,
    );
    draw_layer_pixmap(
        &intermediate,
        x,
        y,
        parent,
        second_pass,
        layer.alpha,
        !layer.clip_applied_in_content,
    );
}

pub(super) fn apply_layer(layer: &Layer<'_>, parent: &mut Layer<'_>) {
    let Some(composite_rect) = layer_composite_rect(layer, parent) else {
        return;
    };
    let Some(layer_rect) = root_rect_to_local_int_rect(layer, composite_rect) else {
        return;
    };
    let x = composite_rect.x() - round_to_i32(parent.origin.x);
    let y = composite_rect.y() - round_to_i32(parent.origin.y);

    match determine_blend_strategy(&layer.blend_mode) {
        BlendStrategy::SinglePass(blend_mode) => {
            draw_layer_region_at(
                parent,
                layer.pixmap.as_ref(),
                layer_rect,
                x,
                y,
                blend_mode,
                layer.alpha,
                !layer.clip_applied_in_content,
            );
        }
        BlendStrategy::MultiPass {
            first_pass,
            second_pass,
        } => apply_layer_multipass(
            layer,
            parent,
            layer_rect,
            x,
            y,
            composite_rect.width(),
            composite_rect.height(),
            first_pass,
            second_pass,
        ),
    }
}
