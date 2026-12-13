// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

use anyrender::AntiAliasing as Aa;
use anyrender::filters::FilterEffect;
use imaging::filter::{FilterColorSpace, FilterId, FilterInput, FilterPrimitiveKind};
use imaging::kurbo::Rect;
use imaging::peniko::{
    Blob, Gradient, ImageAlphaType, ImageBrush, ImageData, ImageFormat, ImageSampler, Mix,
};
use imaging::record::Command;

use super::*;

const AREA: Rect = Rect::new(0., 0., 20., 12.);
const ID: Affine = Affine::IDENTITY;

fn paint(target: &mut impl PaintScene) {
    target.fill(Fill::NonZero, ID, Color::BLACK, None, &AREA, Aa::Enabled);
}

#[test]
fn recorded_stroke_keeps_coverage_and_brush_space_under_replay() {
    let mut source = anyrender::Scene::new();
    let style = Stroke::new(3.);
    let gradient =
        Gradient::new_linear((0., 0.), (12., 0.)).with_stops([Color::BLACK, Color::WHITE]);
    let local = Affine::translate((4., 1.));
    let brush_space = Affine::scale(3.);
    source.stroke(
        &style,
        local,
        &gradient,
        Some(brush_space),
        &AREA,
        Aa::Disabled,
    );
    let mut target = SceneBuilder::new();
    let placement = Affine::scale(2.);
    target.append_scene(source, placement);
    let scene = target.finish().unwrap();
    let [
        Draw::Stroke {
            transform,
            brush,
            brush_transform,
            anti_aliasing,
            stroke,
            ..
        },
    ] = scene.draws()
    else {
        panic!()
    };
    assert_eq!(*transform, placement * local);
    assert_eq!(*brush_transform, Some(brush_space));
    assert_eq!(*brush, Brush::Gradient(gradient));
    assert_eq!(*anti_aliasing, AntiAliasing::Disabled);
    assert_eq!(*stroke, style);
}

#[test]
fn mask_only_wraps_earlier_siblings_inside_its_layer() {
    let mut source = anyrender::Scene::new();
    paint(&mut source);
    source.push_layer(Fill::EvenOdd, Mix::Multiply, 0.5, ID, &AREA, None, None);
    source.push_clip_layer(Fill::NonZero, ID, &AREA);
    paint(&mut source);
    source.pop_layer();
    let offset = Affine::translate((2., 0.));
    source.push_mask_layer(Fill::EvenOdd, anyrender::MaskMode::Luminance, offset, &AREA);
    paint(&mut source);
    source.pop_layer();
    paint(&mut source);
    source.pop_layer();
    let result = from_scene(&source).unwrap();
    let [
        Command::Draw(_),
        Command::PushGroup(group),
        Command::PushGroup(masked),
        Command::PushClip(_),
        Command::Draw(_),
        Command::PopClip,
        Command::PopGroup,
        Command::Draw(_),
        Command::PopGroup,
    ] = result.commands()
    else {
        panic!()
    };
    assert_eq!(
        result.group(*group).composite,
        Composite::new(Mix::Multiply.into(), 0.5)
    );
    let mask = result.mask(result.group(*masked).mask.as_ref().unwrap().mask);
    assert_eq!(
        mask.mode,
        MaskMode::Luminance {
            color_space: MaskColorSpace::Srgb
        }
    );
    let [Command::PushClip(clip), Command::Draw(_), Command::PopClip] = mask.scene.commands()
    else {
        panic!()
    };
    assert!(
        matches!(mask.scene.clip(*clip), Clip::Fill { transform, fill_rule: Fill::EvenOdd, .. } if *transform == offset)
    );
}

#[test]
fn repeated_patterns_share_the_translated_tile_and_raster() {
    let image = ImageBrush::new(ImageData {
        data: Blob::from(vec![1, 2, 3, 255]),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width: 1,
        height: 1,
    });
    let mut tile = anyrender::Scene::new();
    tile.draw_image(image.as_ref(), ID);
    let pattern = anyrender::Pattern::new(tile, AREA);
    let mut target = SceneBuilder::new();
    for _ in 0..2 {
        target.fill(Fill::NonZero, ID, &pattern, None, &AREA, Aa::Enabled);
    }
    let scene = target.finish().unwrap();
    let [
        Draw::Fill {
            brush: Brush::Pattern(first),
            ..
        },
        Draw::Fill {
            brush: Brush::Pattern(second),
            ..
        },
    ] = scene.draws()
    else {
        panic!()
    };
    assert!(std::ptr::eq(first.scene(), second.scene()));
    assert_eq!(first.tile(), AREA);
    assert_eq!(
        first.scene().draws()[0]
            .brush()
            .unwrap()
            .as_ref()
            .as_raster(),
        Some(image.as_ref().into())
    );
}

#[test]
fn glyph_run_preserves_style_positions_variations_and_alpha() {
    let font = FontData::new(Blob::from(vec![0, 1, 2, 3]), 0);
    let mut target = SceneBuilder::new();
    let stroke = Stroke::new(0.75);
    target.draw_glyphs(
        &font,
        24.,
        anyrender::GlyphPixelSnap::Baseline,
        &[10, 20],
        Vec2::new(0.1, 0.2),
        &stroke,
        Color::BLACK,
        0.4,
        ID,
        Some(Affine::scale(2.)),
        [anyrender::Glyph {
            id: 42,
            x: 2.,
            y: 3.,
        }]
        .into_iter(),
        Aa::Enabled,
    );
    let scene = target.finish().unwrap();
    let [Draw::GlyphRun(run)] = scene.draws() else {
        panic!()
    };
    assert_eq!(run.style, GlyphStyle::Stroke(stroke));
    assert_eq!(
        run.glyphs,
        [Glyph {
            id: 42,
            x: 2.,
            y: 3.
        }]
    );
    assert_eq!(run.normalized_coords, [10, 20]);
    assert_eq!(run.composite.alpha, 0.4);
    assert_eq!(run.font_embolden, Vec2::new(0.1, 0.2));
    assert_eq!(run.pixel_snap, GlyphPixelSnap::Baseline);
    assert_eq!(run.glyph_transform, Some(Affine::scale(2.)));
}

#[test]
fn filter_graph_keeps_connections_regions_and_color_space() {
    let effects = [FilterEffect::blur(2.), FilterEffect::opacity(0.5)];
    let graph = anyrender::Filter::linear_list(effects, AREA);
    let region = graph.nodes()[0].region;
    let subregion = graph.nodes()[1].subregion;
    let mut target = SceneBuilder::new();
    target.push_layer(
        Fill::NonZero,
        Mix::Normal,
        1.,
        ID,
        &AREA,
        Some(Arc::new(graph)),
        None,
    );
    paint(&mut target);
    target.pop_layer();
    let scene = target.finish().unwrap();
    let Command::PushGroup(group) = scene.commands()[0] else {
        panic!()
    };
    let FilterEffects::Graph(graph) = &scene.group(group).filters else {
        panic!()
    };
    assert_eq!(graph.region, region);
    assert_eq!(graph.primitives[1].output_region, Some(subregion));
    assert_eq!(graph.primitives[1].color_space, FilterColorSpace::Srgb);
    assert!(matches!(
        graph.primitives[1].kind,
        FilterPrimitiveKind::ColorMatrix {
            input: FilterInput::Result(FilterId(0)),
            ..
        }
    ));
    assert_eq!(graph.output, FilterInput::Result(FilterId(1)));
}

#[test]
fn displacement_uses_the_noise_result_and_original_graphic() {
    use anyrender::filters::{self as ar, FilterInputs, displacement, turbulence};
    use imaging::filter::{ColorChannel, TurbulenceKind};
    let mut graph = anyrender::Filter::new(AREA);
    let noise = graph.add(
        FilterEffect::Turbulence(turbulence::TurbulenceFilter {
            base_frequency_x: 0.25,
            base_frequency_y: 0.5,
            num_octaves: 2,
            seed: -2.75,
            stitch_tiles: true,
            turbulence_type: turbulence::TurbulenceType::FractalNoise,
        }),
        FilterInputs::NONE,
    );
    graph.add(
        FilterEffect::DisplacementMap(displacement::DisplacementMapFilter {
            scale: 7.,
            x_channel: displacement::ColorChannel::Blue,
            y_channel: displacement::ColorChannel::Green,
        }),
        FilterInputs::dual(
            ar::FilterInput::Source(ar::FilterSource::SourceGraphic),
            ar::FilterInput::Result(noise),
        ),
    );
    let FilterEffects::Graph(graph) = SceneBuilder::new().filters(&graph).unwrap() else {
        panic!()
    };
    graph.validate().unwrap();
    assert!(matches!(
        graph.primitives[0].kind,
        FilterPrimitiveKind::Turbulence {
            seed: -2,
            stitch_tiles: true,
            kind: TurbulenceKind::FractalNoise,
            ..
        }
    ));
    assert!(matches!(
        graph.primitives[1].kind,
        FilterPrimitiveKind::DisplacementMap {
            input: FilterInput::SourceGraphic,
            displacement: FilterInput::Result(FilterId(0)),
            x_channel: ColorChannel::Blue,
            y_channel: ColorChannel::Green,
            ..
        }
    ));
}

#[test]
fn lighting_preserves_geometry_and_rejects_custom_spacing() {
    use anyrender::filters::lighting as l;
    use imaging::filter::LightSource;
    let light = l::LightSource::Point(l::PointLightSource {
        x: 3.,
        y: 5.,
        z: 9.,
    });
    let lighting = |spacing| {
        anyrender::Filter::linear_list(
            [
                FilterEffect::DiffuseLighting(l::DiffuseLightingFilter {
                    surface_scale: 1.,
                    diffuse_constant: 0.5,
                    kernel_unit_length: 1.,
                    light_source: light.clone(),
                    lighting_color: Color::WHITE,
                }),
                FilterEffect::SpecularLighting(l::SpecularLightingFilter {
                    surface_scale: 2.,
                    specular_constant: 0.25,
                    specular_exponent: 4.,
                    kernel_unit_length: spacing,
                    light_source: light.clone(),
                    lighting_color: Color::WHITE,
                }),
            ],
            AREA,
        )
    };
    let mut builder = SceneBuilder::new();
    let FilterEffects::Graph(graph) = builder.filters(&lighting(1.)).unwrap() else {
        panic!()
    };
    graph.validate().unwrap();
    assert!(matches!(
        graph.primitives[0].kind,
        FilterPrimitiveKind::DiffuseLighting {
            light: LightSource::Point {
                position: [3., 5., 9.]
            },
            diffuse_constant: 0.5,
            ..
        }
    ));
    assert!(matches!(
        graph.primitives[1].kind,
        FilterPrimitiveKind::SpecularLighting {
            input: FilterInput::Result(FilterId(0)),
            specular_exponent: 4.,
            ..
        }
    ));
    assert!(matches!(
        builder.filters(&lighting(2.)),
        Err(Error::UnsupportedFilter { index: 1 })
    ));
}

#[test]
fn blurred_inset_shadow_clips_after_blurring() {
    let mut target = SceneBuilder::new();
    let scale = Affine::scale(2.);
    target.draw_box_shadow(
        scale,
        &AREA.into(),
        Vec2::ZERO,
        1.,
        2.,
        Color::BLACK,
        BoxShadowKind::Inset,
    );
    let scene = target.finish().unwrap();
    let [
        Command::PushGroup(group),
        Command::Draw(_),
        Command::PopGroup,
    ] = scene.commands()
    else {
        panic!()
    };
    let group = scene.group(*group);
    assert!(group.clip.is_some());
    assert_eq!(group.filter_transform, scale);
    assert_eq!(group.filters, FilterEffects::Chain(vec![Filter::blur(2.)]));
}

#[test]
fn first_error_survives_until_reset() {
    let mut target = SceneBuilder::new();
    target.fill(
        Fill::NonZero,
        ID,
        PaintRef::Custom(&42_u8),
        None,
        &AREA,
        Aa::Enabled,
    );
    target.pop_layer();
    assert!(matches!(target.finish(), Err(Error::CustomPaint)));

    let mut target = SceneBuilder::new();
    target.pop_layer();
    target.reset();
    paint(&mut target);
    assert_eq!(target.finish().unwrap().draws().len(), 1);
}

#[test]
fn malformed_layers_are_rejected() {
    let mut target = SceneBuilder::new();
    target.pop_layer();
    assert!(matches!(target.finish(), Err(Error::UnexpectedPop)));
    let mut target = SceneBuilder::new();
    target.push_clip_layer(Fill::NonZero, ID, &AREA);
    assert!(matches!(target.finish(), Err(Error::UnclosedLayers)));
}

#[test]
fn upstream_resources_and_unsupported_effects_are_identifiable() {
    let mut target = SceneBuilder::new();
    let id = anyrender::ResourceId::new();
    let paint = PaintRef::Resource(ImageBrush {
        image: id,
        sampler: ImageSampler::default(),
    });
    target.fill(Fill::NonZero, ID, paint, None, &AREA, Aa::Enabled);
    assert!(matches!(target.finish(), Err(Error::ResourcePaint(resource)) if resource == id));

    let mut target = SceneBuilder::new();
    let mut graph = anyrender::Filter::new(AREA);
    graph.add(
        FilterEffect::blur(1.),
        anyrender::filters::FilterInputs::NONE,
    );
    graph.add(
        FilterEffect::Offset(Vec2::ZERO),
        anyrender::filters::FilterInputs::single(anyrender::filters::FilterInput::Source(
            anyrender::filters::FilterSource::BackgroundImage,
        )),
    );
    target.push_layer(
        Fill::NonZero,
        Mix::Normal,
        1.,
        ID,
        &AREA,
        Some(Arc::new(graph)),
        None,
    );
    target.pop_layer();
    assert!(matches!(
        target.finish(),
        Err(Error::UnsupportedFilter { index: 1 })
    ));
}

#[test]
fn nested_masks_belong_to_the_mask_drawing() {
    let mut target = SceneBuilder::new();
    paint(&mut target);
    for _ in 0..2 {
        target.push_mask_layer(Fill::NonZero, anyrender::MaskMode::Alpha, ID, &AREA);
        paint(&mut target);
    }
    target.pop_layer();
    target.pop_layer();
    let scene = target.finish().unwrap();
    let Command::PushGroup(group) = scene.commands()[0] else {
        panic!()
    };
    let mask_scene = &scene
        .mask(scene.group(group).mask.as_ref().unwrap().mask)
        .scene;
    let Command::PushGroup(inner) = mask_scene.commands()[1] else {
        panic!()
    };
    let inner_mask = mask_scene.mask(mask_scene.group(inner).mask.as_ref().unwrap().mask);
    assert_eq!(inner_mask.scene.draws().len(), 1);
}

#[test]
fn invalid_output_is_reported_by_imaging_validation() {
    let mut target = SceneBuilder::new();
    target.push_layer(Fill::NonZero, Mix::Normal, f32::NAN, ID, &AREA, None, None);
    paint(&mut target);
    target.pop_layer();
    assert!(matches!(target.finish(), Err(Error::InvalidScene(_))));
}
