// Copyright 2026 the Imaging Authors
// SPDX-License-Identifier: Apache-2.0 OR MIT

//! Render animated Velato layer effects through Imaging and Skia.

#![cfg(feature = "skia")]

use imaging::{
    Filter, RgbaImage,
    filter::{EdgeMode, FilterEffectsRef},
    record::{Command, Scene},
};
use imaging_skia::SkiaCpuRenderer;
use kurbo::{Affine, Rect, Shape as _};
use peniko::{Brush, Color};
use velato_imaging::{
    RendererExt,
    velato::{
        self,
        model::{
            Animated, Brush as VelatoBrush, Content, Draw, Geometry, Layer, LayerEffect, Shape,
            Time, Value,
        },
    },
};

const SIZE: u16 = 48;

fn animated(values: [f64; 2]) -> Value<f64> {
    Value::Animated(Animated {
        times: [0.0, 10.0]
            .map(|frame| Time {
                frame,
                in_tangent: None,
                out_tangent: None,
                hold: false,
            })
            .to_vec(),
        values: values.to_vec(),
    })
}

fn composition(effects: Vec<LayerEffect>, color: Color) -> velato::Composition {
    velato::Composition {
        width: usize::from(SIZE),
        height: usize::from(SIZE),
        layers: vec![Layer {
            effects,
            opacity: Value::Fixed(100.0),
            frames: 0.0..20.0,
            stretch: 1.0,
            content: Content::Shape(vec![
                Shape::Geometry(Geometry::Fixed(
                    Rect::new(8.0, 8.0, 16.0, 16.0).path_elements(0.1).collect(),
                )),
                Shape::Draw(Draw {
                    stroke: None,
                    brush: VelatoBrush::Fixed(Brush::Solid(color)),
                    opacity: Value::Fixed(100.0),
                }),
            ]),
            ..Layer::default()
        }],
        ..velato::Composition::default()
    }
}

fn record(composition: &velato::Composition, frame: f64, transform: Affine) -> Scene {
    velato::Renderer::new()
        .render_to_imaging_scene(composition, frame, transform, 1.0)
        .unwrap()
}

fn render(scene: &Scene) -> RgbaImage {
    SkiaCpuRenderer::new()
        .render_scene(scene, SIZE.into(), SIZE.into())
        .unwrap()
}

fn pixel(image: &RgbaImage, x: usize, y: usize) -> [u8; 4] {
    image.data.as_chunks::<4>().0[y * usize::from(SIZE) + x]
}

#[test]
fn blur_uses_the_evaluated_radius_axis_and_edge_mode() {
    let animation = composition(
        vec![LayerEffect::GaussianBlur {
            blurriness: animated([0.0, 10.0]),
            dimensions: Value::Fixed(2.0),
            wrap: animated([0.0, 1.0]),
        }],
        Color::WHITE,
    );

    let before = record(&animation, 0.0, Affine::IDENTITY);
    assert_eq!(pixel(&render(&before), 7, 12), [0; 4]);
    for (frame, expected_edge) in [(5.0, EdgeMode::Duplicate), (10.0, EdgeMode::Wrap)] {
        let scene = record(&animation, frame, Affine::IDENTITY);
        let Command::PushGroup(id) = scene.commands()[1] else {
            panic!("expected a blur group inside the composition clip");
        };
        let FilterEffectsRef::Chain(filters) = scene.group(id).filters.as_ref() else {
            panic!("expected a blur filter chain");
        };
        let [
            Filter::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            },
        ] = filters
        else {
            panic!("expected only a Gaussian blur");
        };
        assert!(
            (std_deviation_x - frame * 0.3).abs() < 1e-12,
            "blur radius follows the evaluated frame",
        );
        assert_eq!(*std_deviation_y, 0.0);
        assert_eq!(*edge_mode, expected_edge);
        let image = render(&scene);
        assert!(pixel(&image, 7, 12)[3] > 0, "blur extends along x");
        assert_eq!(pixel(&image, 12, 7), [0; 4]);
    }
}

#[test]
fn drop_shadow_tracks_frame_and_transform_under_the_source() {
    let animation = composition(
        vec![LayerEffect::DropShadow {
            color: Value::Fixed(Color::from_rgb8(0, 0, 255)),
            opacity: Value::Fixed(255.0),
            angle: Value::Fixed(90.0),
            distance: animated([0.0, 8.0]),
            softness: Value::Fixed(0.0),
        }],
        Color::WHITE,
    );

    let transform = Affine::scale(2.0);
    let before = render(&record(&animation, 0.0, transform));
    let after = render(&record(&animation, 10.0, transform));
    assert_eq!(pixel(&before, 36, 24), [0; 4]);
    assert_eq!(pixel(&after, 36, 24), [0, 0, 255, 255]);
    assert_eq!(pixel(&after, 24, 24), [255; 4]);
}

#[test]
fn fill_recolors_existing_coverage_with_animated_opacity() {
    let animation = composition(
        vec![LayerEffect::Fill {
            color: Value::Fixed(Color::from_rgba8(255, 0, 0, 0)),
            opacity: animated([0.0, 0.5]),
        }],
        Color::from_rgba8(0, 0, 255, 128),
    );

    let before = render(&record(&animation, 0.0, Affine::IDENTITY));
    let after = render(&record(&animation, 10.0, Affine::IDENTITY));
    assert_eq!(pixel(&before, 12, 12), [0; 4]);
    assert_eq!(pixel(&after, 12, 12), [255, 0, 0, 64]);
    assert_eq!(pixel(&after, 4, 4), [0; 4]);
}

#[test]
fn tint_interpolates_between_original_and_mapped_color_with_the_same_alpha() {
    let animation = composition(
        vec![LayerEffect::Tint {
            black: Value::Fixed(Color::from_rgb8(0, 0, 255)),
            white: Value::Fixed(Color::from_rgb8(0, 255, 0)),
            amount: animated([0.0, 100.0]),
        }],
        Color::from_rgba8(255, 0, 0, 128),
    );

    for (frame, expected) in [
        (0.0, [255_u8, 0, 0, 128]),
        (5.0, [128, 27, 100, 128]),
        (10.0, [0, 54, 201, 128]),
    ] {
        let image = render(&record(&animation, frame, Affine::IDENTITY));
        let actual = pixel(&image, 12, 12);
        assert!(
            actual
                .into_iter()
                .zip(expected)
                .all(|(actual, expected)| actual.abs_diff(expected) <= 1),
            "at frame {frame}: got {actual:?}, expected {expected:?}",
        );
        assert_eq!(pixel(&image, 4, 4), [0; 4]);
    }
}

#[test]
fn filter_layers_follow_authored_order_and_apply_layer_opacity_once() {
    let mut animation = composition(
        vec![
            LayerEffect::Fill {
                color: Value::Fixed(Color::BLACK),
                opacity: Value::Fixed(0.5),
            },
            LayerEffect::Tint {
                black: Value::Fixed(Color::from_rgb8(0, 0, 255)),
                white: Value::Fixed(Color::WHITE),
                amount: Value::Fixed(100.0),
            },
        ],
        Color::WHITE,
    );
    animation.layers[0].opacity = Value::Fixed(50.0);

    let image = render(&record(&animation, 0.0, Affine::IDENTITY));
    assert_eq!(pixel(&image, 12, 12), [0, 0, 255, 64]);
    assert_eq!(pixel(&image, 4, 4), [0; 4]);
}
