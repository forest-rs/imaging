// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use imaging::filter::{
    FilterColorSpace, FilterGraph, FilterId, FilterInput, FilterPrimitive, FilterPrimitiveKind,
};
use imaging::record::{AppliedMask, ContextNote, Group, Mask, Scene};
use imaging::{ContextRef, ExternalImage, GroupRef, MaskMode, Painter, SourceLocationRef};
use kurbo::{Affine, Rect};
use peniko::{Color, ImageAlphaType};

use crate::{Error, SkiaCpuRenderer};

fn draw_unbound_image(painter: &mut Painter<'_, Scene>) {
    let image = ExternalImage::new(1, 1, ImageAlphaType::AlphaPremultiplied);
    painter.draw_image(&image, Affine::IDENTITY);
}

#[test]
fn traces_the_first_error_in_deferred_masked_content() {
    let mut scene = Scene::new();
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let outer = ContextRef::widget(17, Some(SourceLocationRef::new("editor.rs", 8, 2)));
    let content = ContextRef::slot("preview", None);
    Painter::new(&mut scene).with_context_ref(outer, |painter| {
        painter.with_masked_group(
            MaskMode::Alpha,
            |mask| mask.fill_rect(bounds, Color::WHITE),
            |group| {
                group.with_context_ref(content, draw_unbound_image);
                group.with_context_ref(ContextRef::slot("later", None), draw_unbound_image);
            },
        );
    });

    let mut renderer = SkiaCpuRenderer::new();
    let failure = renderer.render_scene(&scene, 8, 8).unwrap_err();
    assert!(matches!(failure.error, Error::UnsupportedExternalImage));
    assert_eq!(
        failure.contexts,
        [ContextNote::from(outer), ContextNote::from(content)]
    );
    let mut clean = Scene::new();
    Painter::new(&mut clean).fill_rect(bounds, Color::WHITE);
    let image = renderer.render_scene(&clean, 8, 8).unwrap();
    assert!(image.data.iter().all(|channel| *channel == 255));
}

#[test]
fn traces_a_mask_with_the_scopes_at_group_entry() {
    let mut scene = Scene::new();
    let outer = ContextRef::label("mask owner", None);
    let mask_context = ContextRef::label("image inside mask", None);
    let mut mask = Scene::new();
    Painter::new(&mut mask).with_context_ref(mask_context, draw_unbound_image);
    let mask = scene.define_mask(Mask::new(MaskMode::Alpha, mask));
    scene.push_context_ref(outer);
    scene.push_group(Group {
        mask: Some(AppliedMask::new(mask)),
        ..Group::default()
    });
    scene.pop_context();
    let current = ContextRef::label("context at group exit", None);
    scene.push_context_ref(current);
    Painter::new(&mut scene).fill_rect(Rect::new(0.0, 0.0, 8.0, 8.0), Color::WHITE);
    scene.pop_group();
    scene.pop_context();

    let failure = SkiaCpuRenderer::new()
        .render_scene(&scene, 8, 8)
        .unwrap_err();
    assert!(matches!(failure.error, Error::UnsupportedExternalImage));
    assert_eq!(
        failure.contexts,
        [ContextNote::from(outer), ContextNote::from(mask_context)]
    );
}

#[test]
fn traces_filter_image_scene_commands() {
    let mut scene = Scene::new();
    let outer = ContextRef::label("filter owner", None);
    let filter_context = ContextRef::label("filter image", None);
    let mut image_scene = Scene::new();
    Painter::new(&mut image_scene).with_context_ref(filter_context, draw_unbound_image);
    let bounds = Rect::new(0.0, 0.0, 8.0, 8.0);
    let graph = FilterGraph {
        region: bounds,
        primitives: vec![FilterPrimitive {
            working_region: None,
            output_region: None,
            color_space: FilterColorSpace::Srgb,
            kind: FilterPrimitiveKind::Image {
                scene: Box::new(image_scene),
            },
        }],
        output: FilterInput::Result(FilterId(0)),
    };
    Painter::new(&mut scene).with_context_ref(outer, |painter| {
        painter.with_group(GroupRef::new().with_filter_graph(&graph), |painter| {
            painter.fill_rect(bounds, Color::WHITE);
        });
    });

    let failure = SkiaCpuRenderer::new()
        .render_scene(&scene, 8, 8)
        .unwrap_err();
    assert!(matches!(failure.error, Error::UnsupportedExternalImage));
    assert_eq!(
        failure.contexts,
        [ContextNote::from(outer), ContextNote::from(filter_context)]
    );
}
